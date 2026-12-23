//! 画面キャプチャ (`--capture-dir <dir>`)。UI Rev3 レビュー用に、主要な画面を台本どおりに作って PNG に保存する。
//!
//! 場面ごとにウィンドウの内寸 (1920×1200 / 1280×720 / 844×390) を指定でき、`ViewportCommand::InnerSize` で合わせ込む。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;
use gsg_core::script::ScopeKey;
use gsg_core::{ProvinceId, SimCommand};

use crate::ui::breakdown::{BreakdownState, BreakdownTarget};
use crate::ui::inspect::InspectPage;
use crate::session::Confirm;
use crate::ui::nation_view::DipPage;
use crate::GsgApp;

/// 台本の 1 場面。
struct Shot {
    /// 保存するファイル名 (拡張子なし)。
    name: &'static str,
    /// この場面の状態を作る台本番号 (`None` = 直前の状態のまま、ウィンドウの大きさだけ変える)。
    setup: Option<usize>,
    /// ウィンドウの内寸 (論理 pt)。
    size: (f32, f32),
}

const DESKTOP: (f32, f32) = (1920.0, 1200.0);
const LAPTOP: (f32, f32) = (1280.0, 720.0);
const PHONE: (f32, f32) = (844.0, 390.0);

const fn shot(name: &'static str, setup: Option<usize>, size: (f32, f32)) -> Shot {
    Shot { name, setup, size }
}

/// UI Rev3 のレビュー用の場面。主要画面は 1920×1200、メインのプレイ画面は 1280×720 / 844×390 の変種も撮る。
const SHOTS: [Shot; 74] = [
    shot("01_nation_select", Some(0), DESKTOP),
    shot("01_nation_select_1280x720", None, LAPTOP),
    shot("01_nation_select_844x390", None, PHONE),
    shot("02_play_player_mode", Some(1), DESKTOP),
    shot("02_play_player_mode_1280x720", None, LAPTOP),
    shot("02_play_player_mode_844x390", None, PHONE),
    shot("03_province_and_army", Some(2), DESKTOP),
    shot("03_province_and_army_1280x720", None, LAPTOP),
    shot("03_province_and_army_844x390", None, PHONE),
    shot("04_diplomacy_and_foreign", Some(3), DESKTOP),
    shot("05_toast_after_failed_order", Some(8), DESKTOP),
    shot("06_unit_and_battle", Some(4), DESKTOP),
    shot("06_unit_and_battle_844x390", None, PHONE),
    shot("07_menu_and_log", Some(5), DESKTOP),
    shot("07_menu_and_log_844x390", None, PHONE),
    shot("08_match_end", Some(6), DESKTOP),
    shot("08_match_end_844x390", None, PHONE),
    shot("09_developer_mode", Some(7), DESKTOP),
    // M4b-2: 政策の一覧と出来事の窓 (events.json のあるシナリオだけ。無ければ飛ばす)。
    shot("10_decisions_and_event", Some(9), DESKTOP),
    shot("10_decisions_and_event_844x390", None, PHONE),
    // 終局の種類ごとの画面 (支配率勝利 / 判定勝ち / 滅亡 / 続行後の完全制圧)。完全制圧は 08_match_end。
    shot("11_end_land_control", Some(11), DESKTOP),
    shot("12_end_time_limit", Some(12), DESKTOP),
    shot("12_end_time_limit_844x390", None, PHONE),
    shot("13_end_player_eliminated", Some(13), DESKTOP),
    shot("14_end_conquest_after_win", Some(14), DESKTOP),
    // M5a Step 2: 要所のマーカー + 首都陥落のトースト / 収入の内訳カード / 陥落後の攻撃の内訳 (州タグと修正値のあるシナリオだけ)。
    shot("15_landmarks_and_capital_toast", Some(15), DESKTOP),
    shot("15_landmarks_and_capital_toast_844x390", Some(15), PHONE),
    shot("16_breakdown_income", Some(16), DESKTOP),
    shot("16_breakdown_income_844x390", Some(16), PHONE),
    shot("17_breakdown_attack_after_fall", Some(17), DESKTOP),
    shot("17_breakdown_attack_after_fall_844x390", Some(17), PHONE),
    // M5a Step 4: 首都陥落 → 臨時首都 (☆) への遷都のトースト。県パネルは臨時首都 (要所の行と勝利点)。
    shot("18_temporary_capital", Some(18), DESKTOP),
    shot("18_temporary_capital_844x390", Some(18), PHONE),
    // M5b Step 3: 戦争中の外交パネル (講和の 2 択と見込み) / AI からの講和の提案カード / 講和後の地図 (割譲された県)。
    shot("19_diplomacy_peace_options", Some(19), DESKTOP),
    shot("19_diplomacy_peace_options_844x390", Some(19), PHONE),
    shot("20_peace_proposal_card", Some(20), DESKTOP),
    shot("20_peace_proposal_card_844x390", Some(20), PHONE),
    shot("21_map_after_cession", Some(21), DESKTOP),
    shot("21_map_after_cession_844x390", Some(21), PHONE),
    shot("22_region_mode_after_cession", Some(22), DESKTOP),
    // M5c Step 1: 国名ラベル (国家モード・初期配置の拡大なし) と結果共有カードの国名。
    shot("23_country_labels", Some(23), DESKTOP),
    shot("23_country_labels_1280x720", None, LAPTOP),
    shot("23_country_labels_844x390", None, PHONE),
    shot("24_share_card_labels", Some(24), DESKTOP),
    shot("24_share_card_labels_844x390", None, PHONE),
    // M5c Step 2: 初回操作ガイド (1 枚目は PC 表記、2・3 枚目はタッチ表記で 844×390)。
    shot("25_guide_card1", Some(25), DESKTOP),
    shot("25_guide_card1_844x390", None, PHONE),
    shot("26_guide_card2_844x390", Some(26), PHONE),
    shot("27_guide_card3_844x390", Some(27), PHONE),
    shot("28_menu_guide_row", Some(28), DESKTOP),
    // 国名ラベルの見直し: 開戦前の初期配置 (占領なし) を 3 つの画面の大きさで。844×390 は 2 倍に拡大した場面も撮る。
    shot("29_country_labels_start", Some(29), DESKTOP),
    shot("29_country_labels_start_1280x720", None, LAPTOP),
    shot("29_country_labels_start_844x390", None, PHONE),
    shot("30_country_labels_start_844x390_zoom2", Some(30), PHONE),
    // UI Rev4 Step 2: 統一インスペクトカード (講和の受諾要因 / 履歴 3 ページと ← 戻る) と、モーダル背面の暗幕。
    shot("31_inspect_peace_factors", Some(31), DESKTOP),
    shot("31_inspect_peace_factors_844x390", Some(31), PHONE),
    shot("32_inspect_back_stack", Some(32), DESKTOP),
    shot("32_inspect_back_stack_844x390", Some(32), PHONE),
    shot("33_scrim_confirm", Some(33), DESKTOP),
    shot("33_scrim_confirm_844x390", Some(33), PHONE),
    // M7b: 外交マップ (外交ルールのないシナリオ。戦争・停戦・占領地だけ)。
    shot("34_diplomacy_map", Some(34), DESKTOP),
    shot("34_diplomacy_map_844x390", None, PHONE),
    // 国家ビュー: 一覧、中立・交戦中・停戦中・自国の国のページ、外交マップ上の国のページ。
    shot("35_nation_list_1280x720", Some(35), LAPTOP),
    shot("35_nation_list_844x390", None, PHONE),
    shot("36_nation_war_1280x720", Some(36), LAPTOP),
    shot("36_nation_war_844x390", None, PHONE),
    shot("37_nation_neutral_1280x720", Some(37), LAPTOP),
    shot("37_nation_neutral_844x390", None, PHONE),
    shot("38_nation_truce_1280x720", Some(38), LAPTOP),
    shot("38_nation_truce_844x390", None, PHONE),
    shot("39_nation_self_1280x720", Some(39), LAPTOP),
    shot("39_nation_self_844x390", None, PHONE),
    shot("40_nation_on_diplomacy_map_1280x720", Some(40), LAPTOP),
    shot("40_nation_on_diplomacy_map_844x390", None, PHONE),
];

/// 日本の試作シナリオ以外 (EJP・CJP が無い。例: 架空の大陸) で撮る場面。
const GENERIC_SHOTS: [Shot; 7] = [
    shot("01_nation_select", Some(0), DESKTOP),
    shot("01_nation_select_844x390", None, PHONE),
    shot("02_play_player_mode", Some(1), DESKTOP),
    shot("02_play_player_mode_844x390", None, PHONE),
    shot("09_developer_mode", Some(10), DESKTOP),
    // M7b: 外交マップ (先頭の 3 陣営の戦争と停戦)。
    shot("11_diplomacy_map", Some(110), DESKTOP),
    shot("11_diplomacy_map_844x390", None, PHONE),
];

/// M7c-2: 画面に出す数値 (`stats` の `display`) を宣言したシナリオで撮る場面。同梱のシナリオには無いので、
/// 試験用のデータで内訳カードを確かめるときに使う。
const STAT_SHOTS: [Shot; 8] = [
    shot("01_stats_province_panel", Some(200), DESKTOP),
    shot("01_stats_province_panel_844x390", None, PHONE),
    shot("02_stats_list", Some(201), DESKTOP),
    shot("02_stats_list_844x390", Some(201), PHONE),
    shot("03_stat_breakdown", Some(202), DESKTOP),
    shot("03_stat_breakdown_844x390", Some(202), PHONE),
    shot("04_stat_modifier_reason", Some(203), DESKTOP),
    shot("04_stat_modifier_reason_844x390", Some(203), PHONE),
];

/// M7d-1: 日数のかかる仕事 (`projects.json`) を定義したシナリオで撮る場面。同梱のシナリオには無いので、試験用の
/// データで画面を確かめるときに使う。
const PROJECT_SHOTS: [Shot; 19] = [
    shot("01_projects_list", Some(300), DESKTOP),
    shot("01_projects_list_1280x720", None, LAPTOP),
    shot("01_projects_list_844x390", None, PHONE),
    shot("02_projects_last_tab_1280x720", Some(301), LAPTOP),
    shot("02_projects_last_tab_844x390", None, PHONE),
    shot("03_project_running_1280x720", Some(302), LAPTOP),
    shot("03_project_running_844x390", None, PHONE),
    shot("04_project_cancel_1280x720", Some(303), LAPTOP),
    shot("04_project_cancel_844x390", None, PHONE),
    shot("05_project_stopped_1280x720", Some(304), LAPTOP),
    shot("05_project_stopped_844x390", None, PHONE),
    shot("06_province_panel_1280x720", Some(305), LAPTOP),
    shot("06_province_panel_844x390", None, PHONE),
    shot("07_projects_of_province_1280x720", Some(306), LAPTOP),
    shot("07_projects_of_province_844x390", None, PHONE),
    shot("08_nation_view_1280x720", Some(307), LAPTOP),
    shot("08_nation_view_844x390", None, PHONE),
    shot("09_project_speed_1280x720", Some(308), LAPTOP),
    shot("09_project_speed_844x390", None, PHONE),
];

/// M7d-2: 施設 (`buildings.json`) を定義したシナリオで撮る場面。[`PROJECT_SHOTS`] と同じく試験用のデータで使う。
const BUILDING_SHOTS: [Shot; 18] = [
    shot("01_province_panel", Some(400), DESKTOP),
    shot("01_province_panel_1280x720", None, LAPTOP),
    shot("01_province_panel_844x390", None, PHONE),
    shot("02_building_list", Some(401), DESKTOP),
    shot("02_building_list_1280x720", None, LAPTOP),
    shot("02_building_list_844x390", None, PHONE),
    shot("03_building_detail", Some(402), DESKTOP),
    shot("03_building_detail_1280x720", None, LAPTOP),
    shot("03_building_detail_844x390", None, PHONE),
    shot("04_building_occupied", Some(403), DESKTOP),
    shot("04_building_occupied_1280x720", None, LAPTOP),
    shot("04_building_occupied_844x390", None, PHONE),
    shot("05_project_completion", Some(404), DESKTOP),
    shot("05_project_completion_1280x720", None, LAPTOP),
    shot("05_project_completion_844x390", None, PHONE),
    shot("06_projects_of_province", Some(405), DESKTOP),
    shot("06_projects_of_province_1280x720", None, LAPTOP),
    shot("06_projects_of_province_844x390", None, PHONE),
];

/// M6 Step 3: 日本 8 地方 (外交有効シナリオ) で撮る場面。
const DIPLOMACY_SHOTS: [Shot; 37] = [
    shot("01_nation_select", Some(0), DESKTOP),
    shot("01_nation_select_844x390", None, PHONE),
    shot("02_diplomacy_panel", Some(100), DESKTOP),
    shot("02_diplomacy_panel_844x390", None, PHONE),
    shot("03_diplomacy_coalition", Some(101), DESKTOP),
    shot("03_diplomacy_coalition_844x390", None, PHONE),
    shot("04_alliance_inspect", Some(102), DESKTOP),
    shot("04_alliance_inspect_844x390", None, PHONE),
    shot("05_alliance_proposal_card", Some(103), DESKTOP),
    shot("05_alliance_proposal_card_844x390", None, PHONE),
    shot("06_declare_war_confirm_callers", Some(104), DESKTOP),
    shot("06_declare_war_confirm_callers_844x390", None, PHONE),
    shot("07_allied_province_panel", Some(105), DESKTOP),
    shot("07_allied_province_panel_844x390", None, PHONE),
    // M7b: 外交マップ (戦争・同盟・包囲網・停戦・占領地が同時にある状態)。凡例は、広い画面で開き、844×390 で閉じて始まる。
    shot("08_diplomacy_map", Some(106), DESKTOP),
    shot("08_diplomacy_map_1280x720", None, LAPTOP),
    shot("08_diplomacy_map_844x390", None, PHONE),
    shot("09_diplomacy_map_legend_844x390", Some(107), PHONE),
    shot("09_diplomacy_map_zoom2_844x390", Some(109), PHONE),
    shot("10_diplomacy_map_other_center", Some(108), DESKTOP),
    shot("10_diplomacy_map_other_center_844x390", None, PHONE),
    // 国家ビュー: 中立 / 最も混んだ場合 (交戦中 + 包囲網に加盟中) / 同盟中 / 停戦中 / 自国 / 外交マップ上 / 包囲網に参加できる。
    shot("11_nation_neutral_1280x720", Some(120), LAPTOP),
    shot("11_nation_neutral_844x390", None, PHONE),
    shot("12_nation_crowded_1280x720", Some(121), LAPTOP),
    shot("12_nation_crowded_844x390", None, PHONE),
    shot("13_nation_allied_1280x720", Some(122), LAPTOP),
    shot("13_nation_allied_844x390", None, PHONE),
    shot("14_nation_truce_1280x720", Some(123), LAPTOP),
    shot("14_nation_truce_844x390", None, PHONE),
    shot("15_nation_self_1280x720", Some(124), LAPTOP),
    shot("15_nation_self_844x390", None, PHONE),
    shot("16_nation_on_diplomacy_map_1280x720", Some(125), LAPTOP),
    shot("16_nation_on_diplomacy_map_844x390", None, PHONE),
    shot("17_nation_coalition_join_1280x720", Some(126), LAPTOP),
    shot("17_nation_coalition_join_844x390", None, PHONE),
    shot("18_nation_list_coalition_1280x720", Some(101), LAPTOP),
    shot("18_nation_list_coalition_844x390", None, PHONE),
];

const SETTLE_FRAMES: u32 = 8;
/// ウィンドウの大きさを合わせる試行回数の上限と、試行の間隔 (フレーム)。
const RESIZE_TRIES: u32 = 24;
const RESIZE_WAIT_FRAMES: u32 = 4;

type Shared = Arc<Mutex<Option<Arc<egui::ColorImage>>>>;

pub struct Capture {
    dir: PathBuf,
    /// 撮る場面の列 (最初のフレームでシナリオを見て選ぶ)。
    shots: Option<&'static [Shot]>,
    step: usize,
    frames: u32,
    requested: bool,
    shot: Shared,
    /// 場面の開始時に台本を適用済みか。
    started: bool,
    /// 目標の内寸に合わせ込み中の試行回数と待機フレーム。
    resize_tries: u32,
    resize_wait: u32,
    /// 最後に要求したウィンドウの内寸。
    last_request: egui::Vec2,
    /// エラーが発生して中断した場合のメッセージ。
    failed: Option<String>,
    /// `main()` へ終了コードを伝えるためのエラー共有枠。
    error_slot: Arc<Mutex<Option<String>>>,
}

impl Capture {
    pub fn new(dir: PathBuf, error_slot: Arc<Mutex<Option<String>>>) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        Self {
            dir,
            shots: None,
            step: 0,
            frames: 0,
            requested: false,
            shot: Shared::default(),
            started: false,
            resize_tries: 0,
            resize_wait: 0,
            last_request: egui::Vec2::ZERO,
            failed: None,
            error_slot,
        }
    }

    fn record_error(&mut self, msg: String) -> bool {
        eprintln!("capture error: {msg}");
        if let Ok(mut g) = self.error_slot.lock() {
            *g = Some(msg.clone());
        }
        self.failed = Some(msg);
        true
    }

    /// 論理内寸が目標に合うまでウィンドウの大きさを要求し続ける。合ったら (あるいは諦めたら) `true`。
    fn fit_window(&mut self, ctx: &egui::Context, target: egui::Vec2) -> bool {
        let cur = ctx.content_rect().size();
        if (cur.x - target.x).abs() <= 1.5 && (cur.y - target.y).abs() <= 1.5 {
            return true;
        }
        if self.resize_wait > 0 {
            self.resize_wait -= 1;
            return false;
        }
        if self.resize_tries >= RESIZE_TRIES {
            eprintln!("capture: ウィンドウを {target:?} にできませんでした (現在 {cur:?})。そのまま撮影します");
            return true;
        }
        // 前回の要求に対する実測の比で補正する (OS の DPI や最小サイズで食い違うため)。
        let base = if self.last_request == egui::Vec2::ZERO { cur } else { self.last_request };
        let req = if self.resize_tries == 0 {
            target
        } else {
            egui::vec2(base.x * target.x / cur.x.max(1.0), base.y * target.y / cur.y.max(1.0))
        };
        self.last_request = req;
        self.resize_tries += 1;
        self.resize_wait = RESIZE_WAIT_FRAMES;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(req));
        false
    }

    pub fn drive(&mut self, app: &mut GsgApp, ctx: &egui::Context) -> bool {
        if self.failed.is_some() {
            return true;
        }
        ctx.request_repaint();
        let shots: &'static [Shot] = self.shots.get_or_insert_with(|| {
            if app.world.buildings().is_present() {
                &BUILDING_SHOTS
            } else if crate::ui::projects::enabled(&app.world) {
                &PROJECT_SHOTS
            } else if app.world.modifiers().stats.iter().any(|s| s.display.is_some()) {
                &STAT_SHOTS
            } else if app.find_top_realm("EJP").is_some() && app.find_top_realm("CJP").is_some() {
                &SHOTS
            } else if app.world.diplomacy_rules().is_some() && app.find_top_realm("KAN").is_some() {
                &DIPLOMACY_SHOTS
            } else {
                &GENERIC_SHOTS
            }
        });
        // 台本が「この場面は撮れない」と返したら飛ばす (setup 9 は events.json が無いとき)。
        while self.step < shots.len() && !self.started && !self.requested && skip_shot(&shots[self.step], app) {
            self.step += 1;
        }
        if self.step >= shots.len() {
            return true;
        }
        let shot = &shots[self.step];
        if !self.requested {
            if !self.started {
                if let Some(id) = shot.setup {
                    if let Err(msg) = setup(id, app, &self.dir) {
                        return self.record_error(msg);
                    }
                }
                self.started = true;
                self.resize_tries = 0;
                self.resize_wait = 0;
                self.last_request = egui::Vec2::ZERO;
            }
            if !self.fit_window(ctx, egui::vec2(shot.size.0, shot.size.1)) {
                self.frames = 0;
                return false;
            }
            // 圧縮レイアウトの途中のフレーム (ウィンドウの大きさ合わせの間) は、固定カードが外交パネルを閉じてしまう。
            // 広い画面の場面では、大きさが合ってから開き直して「カードが外交パネルの右に並ぶ」ところを撮る。
            if (shot.name.starts_with("31_") || shot.name.starts_with("04_alliance_inspect"))
                && !crate::ui::theme::is_compact(egui::vec2(shot.size.0, shot.size.1))
            {
                let tag = if shot.name.starts_with("31_") { "CJP" } else { "KYU" };
                if let Some(r) = app.find_top_realm(tag) {
                    app.diplomacy_nav.open(DipPage::Realm(r));
                }
            }
            self.frames += 1;
            if self.frames > SETTLE_FRAMES {
                let slot = self.shot.clone();
                ctx.request_screenshot(move |img| {
                    if let Ok(mut g) = slot.lock() {
                        *g = Some(img);
                    }
                });
                self.requested = true;
            }
            return false;
        }
        let taken = self.shot.lock().ok().and_then(|mut g| g.take());
        if let Some(img) = taken {
            let path = self.dir.join(format!("{}.png", shot.name));
            match write_png(&path, &img) {
                Ok(()) => println!("captured {} ({}x{})", path.display(), img.resolution()[0], img.resolution()[1]),
                Err(e) => return self.record_error(format!("{} の書き出しに失敗: {e}", path.display())),
            }
            self.step += 1;
            self.frames = 0;
            self.requested = false;
            self.started = false;
        }
        false
    }
}

/// その場面を撮らないか (前の場面を飛ばしたときの大きさ違いも飛ばす)。
fn skip_shot(shot: &Shot, app: &GsgApp) -> bool {
    let needs_events = shot.name.starts_with("10_");
    let needs_landmarks = ["15_", "16_", "17_", "18_", "32_"].iter().any(|p| shot.name.starts_with(p));
    let needs_peace = ["19_", "20_", "21_", "22_", "31_", "33_", "36_", "38_", "39_", "40_"].iter().any(|p| shot.name.starts_with(p));
    (needs_events && !app.world.scripted().is_present())
        || (needs_landmarks && !has_landmarks(app))
        || (needs_peace && !(app.world.scenario().rules.truce_days.is_some() && app.find_top_realm("CJP").is_some()))
}

/// 絵のある州タグ (首都・大都市) と、それに対応する修正値があるシナリオか。
fn has_landmarks(app: &GsgApp) -> bool {
    app.world.modifiers().is_present() && app.world.tag_names().iter().any(|t| crate::ui::landmarks::landmark_icon(&app.world, t).is_some())
}

/// プレイヤー陣営が支配する首都 (州タグ `capital`)。
fn own_capital(app: &GsgApp) -> Option<ProvinceId> {
    app.world
        .provinces
        .iter()
        .find(|p| {
            p.id.0 != 0
                && app.world.province_has_tag(p.id, "capital")
                && p.controller.is_some_and(|c| app.is_player_side(c))
        })
        .map(|p| p.id)
}

/// 新しい対局で、プレイヤーの首都を選んで見せる (要所の行・マーカーが見える状態)。
fn landmark_scene(app: &mut GsgApp) -> Result<ProvinceId, String> {
    fresh_match(app)?;
    let capital = own_capital(app).ok_or_else(|| "プレイヤーの首都 (州タグ capital) がありません".to_string())?;
    app.selected = capital;
    app.selection.clear();
    app.army_panel_open = false;
    if let Some(uv) = crate::ui::anchors::anchor_uv(&app.world, capital) {
        app.camera.center_on(uv);
        app.camera.zoom = app.camera.zoom.max(2.0);
    }
    Ok(capital)
}

/// 数値 `state` を条件つきで下げている修正値 (最初の 1 つ)。
fn stat_contribution(app: &GsgApp, state: BreakdownState) -> Option<(String, gsg_core::ModifierSource)> {
    let gsg_core::ModifierKind::Stat(stat) = state.target.kind else {
        return None;
    };
    let key = state.target.place.unwrap_or(ScopeKey::Realm(state.target.realm));
    let b = app.world.stat_breakdown(stat, key);
    b.contributions
        .into_iter()
        .find(|c| c.source == gsg_core::ModifierSource::Condition && c.mult < gsg_core::Fixed::ZERO)
        .map(|c| (c.modifier, c.source))
}

/// 先頭の陣営で始めて隣の陣営と開戦し、首都 (無ければ先頭の県) の数値のどれかを条件つきの修正値が下げるまで
/// 日を進める。選んだ県と、その数値の内訳を返す。
fn stat_scene(app: &mut GsgApp) -> Result<(ProvinceId, BreakdownState), String> {
    const MAX_DAYS: u64 = 120;
    let tops = app.top_realms();
    let [a, b] = tops.first_chunk::<2>().copied().ok_or_else(|| "陣営が 2 つありません".to_string())?;
    app.restart();
    app.guide.seen = true;
    app.begin_match(Some(a));
    app.camera.reset();
    app.inspect.close();
    let province = own_capital(app)
        .or_else(|| app.world.provinces.iter().find(|p| p.id.0 != 0 && p.controller == Some(a)).map(|p| p.id))
        .ok_or_else(|| "プレイヤーの県がありません".to_string())?;
    app.apply_sim(SimCommand::DeclareWar { a, b }).map_err(|e| format!("DeclareWar failed: {e}"))?;
    // 首都を奪われないように、相手の部隊を解散させておく。
    let units: Vec<_> = app.world.units().iter().filter(|u| u.owner == b).map(|u| u.id).collect();
    for unit in units {
        app.apply_sim(SimCommand::DisbandUnit { unit }).map_err(|e| format!("DisbandUnit failed: {e}"))?;
    }
    app.selected = province;
    app.selection.clear();
    app.army_panel_open = false;
    if let Some(uv) = crate::ui::anchors::anchor_uv(&app.world, province) {
        app.camera.center_on(uv);
        app.camera.zoom = app.camera.zoom.max(2.0);
    }
    let start = app.world.clock().day_index();
    while app.world.clock().day_index() < start + MAX_DAYS {
        let events = app.world.step();
        if !events.iter().any(|e| matches!(e, gsg_core::WorldEvent::DayChanged { .. })) {
            continue;
        }
        // 効いている修正値が最も多い数値を選ぶ (同数なら一覧で先のもの)。
        let found = crate::ui::breakdown::province_stats(&app.world, province, app.ui_mode)
            .into_iter()
            .map(|(stat, key)| {
                let n = app.world.stat_breakdown(stat, key).contributions.len();
                (n, BreakdownState::new(BreakdownTarget::stat(&app.world, stat, key)))
            })
            .filter(|&(_, state)| stat_contribution(app, state).is_some())
            .rev()
            .max_by_key(|&(n, _)| n);
        if let Some((_, state)) = found {
            return Ok((province, state));
        }
    }
    Err(format!("{MAX_DAYS} 日進めても、数値を下げる条件つきの修正値が効きませんでした"))
}

/// 首都を敵 (CJP) に奪わせ、データ駆動の `on_actions` が出す通知 (トースト) までを起こす。
fn stage_capital_fall(app: &mut GsgApp, capital: ProvinceId) -> Result<(), String> {
    let cjp = app.find_top_realm("CJP").ok_or_else(|| "CJP がありません".to_string())?;
    let events = app
        .apply_sim(SimCommand::SetController { province: capital, realm: cjp })
        .map_err(|e| format!("SetController failed: {e}"))?
        .events;
    app.report_tick_events(&events);
    Ok(())
}

/// 首都を敵 (CJP) に奪わせて臨時首都へ遷都させ、遷都のトーストを最後に残す。臨時首都を選び、
/// 占領された本来の首都 (★ の赤枠) と遷都先 (☆) が両方見えるように地図の中心を合わせる。
fn stage_relocation(app: &mut GsgApp, capital: ProvinceId) -> Result<(), String> {
    let cjp = app.find_top_realm("CJP").ok_or_else(|| "CJP がありません".to_string())?;
    let events = app
        .apply_sim(SimCommand::SetController { province: capital, realm: cjp })
        .map_err(|e| format!("SetController failed: {e}"))?
        .events;
    app.report_tick_events(&events);
    let ejp = app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?;
    let temp = app
        .world
        .temporary_capital(ejp)
        .ok_or_else(|| "首都を失っても臨時首都ができませんでした (rules.capital_tag が無いデータです)".to_string())?;
    // 同じ刻に出る首都陥落の修正値のトーストに上書きされないよう、遷都の通知だけをもう一度出す。
    let moved: Vec<_> = events.iter().filter(|e| matches!(e, gsg_core::WorldEvent::TemporaryCapitalChanged { .. })).cloned().collect();
    app.toast_pending = None;
    app.report_tick_events(&moved);
    app.selected = temp;
    let (a, b) = (crate::ui::anchors::anchor_uv(&app.world, capital), crate::ui::anchors::anchor_uv(&app.world, temp));
    if let (Some(a), Some(b)) = (a, b) {
        app.camera.center_on([(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]);
        app.camera.zoom = 2.0;
    }
    Ok(())
}

/// 戦争中の CJP の、割譲できる県 (本来の首都などを除く) を ID 昇順に。
fn cjp_cedable(app: &GsgApp) -> Vec<ProvinceId> {
    let Some(cjp) = app.find_top_realm("CJP") else { return Vec::new() };
    app.world
        .provinces
        .iter()
        .filter(|p| p.id.0 != 0 && app.world.province_owner(p.id) == cjp && !app.world.is_uncedable(p.id))
        .map(|p| p.id)
        .collect()
}

/// 新しい対局で EJP が CJP に宣戦し、CJP の割譲できる県を `n` 個占領した状態にする。占領した県を返す。
fn peace_scene(app: &mut GsgApp, n: usize) -> Result<Vec<ProvinceId>, String> {
    fresh_match(app)?;
    ensure_war(app)?;
    let ejp = app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?;
    let picked: Vec<ProvinceId> = cjp_cedable(app).into_iter().take(n).collect();
    for &province in &picked {
        app.apply_sim(SimCommand::SetController { province, realm: ejp })
            .map_err(|e| format!("SetController failed: {e}"))?;
    }
    app.selected = ProvinceId(0);
    app.selection.clear();
    app.army_panel_open = false;
    if let Some(&first) = picked.first() {
        if let Some(uv) = crate::ui::anchors::anchor_uv(&app.world, first) {
            app.camera.center_on(uv);
            app.camera.zoom = 2.0;
        }
    }
    Ok(picked)
}

fn exec_ok(app: &mut GsgApp, line: &str) -> Result<(), String> {
    let outcome = app.console.submit(line, &mut app.world, app.selected);
    app.handle_submit_outcome(outcome);
    if let Some(last) = app.console.last_log() {
        if last.kind == crate::ui::console::LogKind::Error {
            return Err(format!("コマンド `{line}` が失敗しました: {}", last.text));
        }
    }
    Ok(())
}

fn req_realm(app: &GsgApp, tag: &str) -> Result<gsg_core::RealmId, String> {
    app.find_top_realm(tag).ok_or_else(|| format!("{tag} がありません"))
}

fn reset_diplomacy_match(app: &mut GsgApp, player_tag: &str) -> Result<(), String> {
    app.restart();
    app.ui_mode = crate::ui::UiMode::Player;
    app.show_adjacency_overlay = false;
    app.guide.seen = true;
    app.guide.page = None;
    let p = req_realm(app, player_tag)?;
    app.begin_match(Some(p));
    app.selected = ProvinceId(0);
    app.selection.clear();
    app.army_panel_open = false;
    app.diplomacy_nav.close();
    app.inspect.close();
    app.confirm = None;
    app.toast = None;
    app.toast_pending = None;
    Ok(())
}

/// KAN に CHU と KIN の全ステートを移譲して支配率 30% 超の大国にした状態で `player_tag` で開始する。
fn stage_kan_hegemony(app: &mut GsgApp, player_tag: &str) -> Result<(), String> {
    reset_diplomacy_match(app, player_tag)?;
    let (kan, chu, kin) = (req_realm(app, "KAN")?, req_realm(app, "CHU")?, req_realm(app, "KIN")?);
    let states: Vec<_> = app
        .world
        .states
        .iter()
        .filter(|s| s.id.0 != 0 && s.provinces.iter().any(|&p| matches!(app.world.province_owner(p), r if r == chu || r == kin)))
        .map(|s| s.id)
        .collect();
    for state in states {
        app.world
            .apply_command(SimCommand::SetOwner { state, realm: kan })
            .map_err(|e| format!("SetOwner {state:?} failed: {e}"))?;
    }
    Ok(())
}

/// 新しい対局 (EJP) をプレイヤーモードで始める。終局の場面を独立に作るための下準備。
fn fresh_match(app: &mut GsgApp) -> Result<(), String> {
    app.restart();
    app.ui_mode = crate::ui::UiMode::Player;
    app.show_adjacency_overlay = false;
    let ejp = app.find_top_realm("EJP").ok_or_else(|| "EJP がありません".to_string())?;
    app.begin_match(Some(ejp));
    Ok(())
}

/// 最小のステートだけ CJP に残して、残りすべてをプレイヤー陣営のものにし、決着まで進める。
fn win_all_but_smallest_state(app: &mut GsgApp) -> Result<gsg_core::StateId, String> {
    let ejp = app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?;
    let cjp = app.find_top_realm("CJP").ok_or_else(|| "CJP がありません".to_string())?;
    let smallest = app
        .world
        .states
        .iter()
        .filter(|s| s.id.0 != 0)
        .min_by_key(|s| s.provinces.len())
        .map(|s| s.id)
        .ok_or_else(|| "ステートがありません".to_string())?;
    let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
    for state in states {
        let realm = if state == smallest { cjp } else { ejp };
        app.world
            .apply_command(SimCommand::SetOwner { state, realm })
            .map_err(|e| format!("SetOwner {state:?} failed: {e}"))?;
    }
    exec_ok(app, "tick 24")?;
    if app.world.match_outcome().is_none() {
        return Err("支配率の勝利で決着しませんでした (victory_land_ratio が無いデータです)".to_string());
    }
    Ok(smallest)
}

/// `a` と `b` を停戦中 (停戦のないルールなら戦争中)、`b` と `c` を戦争中にして、外交マップを開く。
fn stage_plain_diplomacy(app: &mut GsgApp, [a, b, c]: [&str; 3]) -> Result<(), String> {
    let (a, b, c) = (req_realm(app, a)?, req_realm(app, b)?, req_realm(app, c)?);
    app.ui_mode = crate::ui::UiMode::Player;
    app.show_adjacency_overlay = false;
    for (x, y, wanted) in [(a, b, false), (b, c, true)] {
        if !app.world.at_war(x, y) {
            app.apply_sim(SimCommand::DeclareWar { a: x, b: y }).map_err(|e| format!("DeclareWar failed: {e}"))?;
        }
        // 停戦のないルール (架空の大陸) では、戦争のままにして色を見せる。
        if !wanted && app.world.scenario().rules.truce_days.is_some() {
            app.apply_sim(SimCommand::MakePeace { a: x, b: y, terms: gsg_core::PeaceTerms::White })
                .map_err(|e| format!("MakePeace failed: {e}"))?;
        }
    }
    app.selected = ProvinceId(0);
    app.toast = None;
    app.toast_pending = None;
    app.set_map_mode(crate::ui::diplomacy_map::MapView::Diplomacy);
    Ok(())
}

/// EJP と CJP を戦争状態にする (試作シナリオは最初から交戦中のことがあるので、その場合はそのまま)。
fn ensure_war(app: &mut GsgApp) -> Result<(), String> {
    match exec_ok(app, "war EJP CJP") {
        Err(e) if e.contains("already at war") => Ok(()),
        other => other,
    }
}

fn setup(step: usize, app: &mut GsgApp, dir: &Path) -> Result<(), String> {
    match step {
        // 1. 国選択モーダル
        0 => {
            app.saves_dir = dir.join("saves");
            // 初回操作ガイドは自動では出さない (台本の 25 番以降で明示的に開く)。
            // 台本の実行中は `capture` を取り出しているので、`begin_match` の判定だけでは止まらない。
            app.guide.seen = true;
        }
        // 2. 通常のプレイ (自領選択なし・クリーンな HUD)
        1 => {
            let ejp = app
                .find_top_realm("EJP")
                .or_else(|| app.top_realms().first().copied())
                .ok_or_else(|| "対局を開始できる陣営がありません".to_string())?;
            app.begin_match(Some(ejp));
            exec_ok(app, "tick 72")?;
            app.selected = ProvinceId(0);
            app.selection.clear();
            app.army_panel_open = false;
        }
        // 3. 左中「第1軍」+ 左下「自国プロヴィンス」同時表示
        2 => {
            app.selected = ProvinceId(13);
            if let Some(u) = app.world.units_at(ProvinceId(13)).next().map(|u| u.id) {
                app.selection.set_single(u);
            }
            app.army_panel_open = true;
        }
        // 4. 外国プロヴィンス + 外交ポップアップ
        3 => {
            app.selected = ProvinceId(33);
            app.selection.clear();
            app.army_panel_open = false;
            app.diplomacy_nav.open(DipPage::List);
        }
        // 5. Rev2 コア戦闘シーン: 宣戦・進軍・戦闘中・左中(戦闘綱引き) + 左下(戦闘県) + 赤アラート + バブル
        4 => {
            app.diplomacy_nav.close();
            ensure_war(app)?;
            let unit = app.world.units_at(ProvinceId(13)).next().map(|u| u.id);
            if let Some(u) = unit {
                app.selection.set_single(u);
            }
            app.order_selected_units_move(ProvinceId(23));
            for _ in 0..400 {
                if !app.world.battles().is_empty() {
                    break;
                }
                exec_ok(app, "tick 1")?;
            }
            if app.world.battles().is_empty() {
                return Err("場面 06_unit_and_battle で戦闘が開始されませんでした".to_string());
            }
            // 数時間戦わせて経過時間 (`h`) と兵力減少を見せる
            exec_ok(app, "tick 6")?;
            if let Some(b) = app.world.battles().first().cloned() {
                app.selected = b.province;
                if let Some(uv) = crate::ui::anchors::anchor_uv(&app.world, b.province) {
                    app.camera.center_on(uv);
                    app.camera.zoom = 2.6;
                }
                if let Some(own_attacker) = b.attackers.iter().chain(&b.defenders).copied().find(|&id| {
                    app.world.unit(id).is_some_and(|u| app.is_player_side(u.owner))
                }) {
                    app.selection.set_single(own_attacker);
                }
            }
            app.army_panel_open = true;
        }
        // 6. 右上メニュー + 右下履歴ポップアップ
        5 => {
            app.camera.reset();
            app.quick_save();
            app.menu_open = true;
            app.log_open = true;
            app.refresh_saves();
        }
        // 7. 終局画面
        6 => {
            app.menu_open = false;
            app.log_open = false;
            let ejp = app.player.ok_or_else(|| "終局場面でプレイヤー陣営が未設定です".to_string())?;
            let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
            for state in states {
                app.world
                    .apply_command(SimCommand::SetOwner { state, realm: ejp })
                    .map_err(|e| format!("SetOwner {state:?} failed: {e}"))?;
            }
            exec_ok(app, "tick 24")?;
            if app.world.match_outcome().is_none() {
                return Err("場面 08_match_end で勝敗が決着しませんでした (victory_land_ratio が無いデータです)".to_string());
            }
        }
        // 9. 命令失敗のトースト (他国ユニットへの命令。上中央に 6 秒)
        8 => {
            app.diplomacy_nav.close();
            app.selected = ProvinceId(0);
            app.selection.clear();
            app.army_panel_open = false;
            let foreign = app.world.units().iter().find(|u| !app.is_player_side(u.owner)).map(|u| u.id);
            if let Some(f) = foreign {
                app.selection.set_single(f);
                app.order_selected_units_move(ProvinceId(13));
                app.selection.clear();
            } else {
                app.notify("他国のユニットには命令できません", true);
            }
        }
        // 8. 開発者モード (画面下中央に開発者帯 + 隣接線 + 内部 ID)
        7 => {
            app.dismiss_end_screen();
            app.ui_mode = crate::ui::UiMode::Developer;
            app.show_adjacency_overlay = true;
            app.selected = ProvinceId(23);
            app.selection.clear();
            app.army_panel_open = false;
        }
        // 10. M4b-2: 政策の一覧と出来事の窓。新しい対局で厭戦気分を上げて出来事を起こす。
        9 => {
            app.restart();
            app.ui_mode = crate::ui::UiMode::Player;
            app.show_adjacency_overlay = false;
            let ejp = app.find_top_realm("EJP").ok_or_else(|| "EJP がありません".to_string())?;
            app.begin_match(Some(ejp));
            ensure_war(app)?;
            exec_ok(app, "setvar realm.war_weariness EJP 65")?;
            for _ in 0..200 {
                if app.world.pending_events().iter().any(|p| p.realm == ejp) {
                    break;
                }
                exec_ok(app, "tick 1")?;
            }
            if !app.world.pending_events().iter().any(|p| p.realm == ejp) {
                return Err("場面 10_decisions_and_event で出来事が起きませんでした".to_string());
            }
            app.selected = ProvinceId(0);
            app.selection.clear();
            app.army_panel_open = false;
            app.decisions_open = true;
        }
        // 11. 支配率勝利 (100% 未満): 最小のステートだけ他国に残して勝つ。
        11 => {
            fresh_match(app)?;
            win_all_but_smallest_state(app)?;
        }
        // 12. 判定勝ち: 期限を 3 日に縮めて決着させる。
        12 => {
            fresh_match(app)?;
            app.world.scenario.rules.max_days = Some(3);
            exec_ok(app, "tick 72")?;
            if app.world.match_outcome().is_none() {
                return Err("場面 12_end_time_limit で期限の決着になりませんでした".to_string());
            }
        }
        // 13. 滅亡: 他陣営が残るまま、プレイヤー陣営が領土と部隊をすべて失う。
        13 => {
            fresh_match(app)?;
            let ejp = app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?;
            let cjp = app.find_top_realm("CJP").ok_or_else(|| "CJP がありません".to_string())?;
            let states: Vec<_> = app.world.states.iter().filter(|s| s.owner == ejp).map(|s| s.id).collect();
            for state in states {
                app.world
                    .apply_command(SimCommand::SetOwner { state, realm: cjp })
                    .map_err(|e| format!("SetOwner {state:?} failed: {e}"))?;
            }
            let units: Vec<_> = app.world.units().iter().filter(|u| u.owner == ejp).map(|u| u.id).collect();
            for unit in units {
                app.world
                    .apply_command(SimCommand::DisbandUnit { unit })
                    .map_err(|e| format!("DisbandUnit {unit:?} failed: {e}"))?;
            }
            exec_ok(app, &format!("tick {}", app.world.clock().ticks_to_next_day()))?;
            if !app.world.eliminated_realms().contains(&ejp) {
                return Err("場面 13_end_player_eliminated で脱落しませんでした".to_string());
            }
        }
        // 14. 支配率勝利のあとに続けて遊び、残りも取って完全制圧 (祝いの画面)。
        14 => {
            fresh_match(app)?;
            let smallest = win_all_but_smallest_state(app)?;
            app.dismiss_end_screen();
            let ejp = app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?;
            app.world
                .apply_command(SimCommand::SetOwner { state: smallest, realm: ejp })
                .map_err(|e| format!("SetOwner {smallest:?} failed: {e}"))?;
            app.check_match_end();
            if app.end_screen != crate::session::EndScreen::Conquest {
                return Err("場面 14_end_conquest_after_win で完全制圧の祝いが出ませんでした".to_string());
            }
        }
        // 15. 要所のマーカー (★ 首都 / 大都市) + 首都陥落のトースト。
        15 => {
            let capital = landmark_scene(app)?;
            stage_capital_fall(app, capital)?;
        }
        // 16. 収入の内訳カード (首都・大都市の加算)。
        16 => {
            landmark_scene(app)?;
            let ejp = app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?;
            app.inspect.pin(crate::ui::inspect::InspectPage::Breakdown(crate::ui::breakdown::BreakdownState::new(
                crate::ui::breakdown::BreakdownTarget::income(ejp, gsg_core::ResourceId::MAIN),
            )));
        }
        // 17. 首都陥落の後の攻撃の内訳 (期限つきの修正値の「残り N 日」)。
        17 => {
            let capital = landmark_scene(app)?;
            stage_capital_fall(app, capital)?;
            let ejp = app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?;
            app.toast_pending = None;
            app.inspect.pin(crate::ui::inspect::InspectPage::Breakdown(crate::ui::breakdown::BreakdownState::new(
                crate::ui::breakdown::BreakdownTarget::of(ejp, gsg_core::ModifierKind::UnitAttack),
            )));
        }
        // 18. 臨時首都 (☆) への遷都と、そのトースト。
        18 => {
            let capital = landmark_scene(app)?;
            stage_relocation(app, capital)?;
        }
        // 19. 戦争中の相手の国家ビュー: 占領地で講和 (N県) と白紙講和の見込み (〇/×) と理由。相手の部隊を解散させて追い込む。
        19 => {
            peace_scene(app, 3)?;
            let cjp = app.find_top_realm("CJP").ok_or_else(|| "CJP がありません".to_string())?;
            let units: Vec<_> = app.world.units().iter().filter(|u| u.owner == cjp).map(|u| u.id).collect();
            for unit in units {
                app.apply_sim(SimCommand::DisbandUnit { unit }).map_err(|e| format!("DisbandUnit failed: {e}"))?;
            }
            app.diplomacy_nav.open(DipPage::Realm(req_realm(app, "CJP")?));
        }
        // 20. AI (CJP) からの講和の提案カード (非モーダル。外交の窓は閉じたまま)。
        20 => {
            peace_scene(app, 2)?;
            let (ejp, cjp) = (
                app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?,
                app.find_top_realm("CJP").ok_or_else(|| "CJP がありません".to_string())?,
            );
            let events = app
                .apply_sim(SimCommand::ProposePeace { from: cjp, to: ejp, terms: gsg_core::PeaceTerms::CedeOccupied })
                .map_err(|e| format!("ProposePeace failed: {e}"))?
                .events;
            app.report_tick_events(&events);
        }
        // 21. 講和のあとの地図 (国家モード): 割譲された県が EJP の色。トースト 「N 県を割譲」。
        21 => {
            peace_scene(app, 3)?;
            let (ejp, cjp) = (
                app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?,
                app.find_top_realm("CJP").ok_or_else(|| "CJP がありません".to_string())?,
            );
            let events = app
                .apply_sim(SimCommand::MakePeace { a: ejp, b: cjp, terms: gsg_core::PeaceTerms::CedeOccupied })
                .map_err(|e| format!("MakePeace failed: {e}"))?
                .events;
            app.report_tick_events(&events);
        }
        // 22. 同じ状況の地方モード: 地方色に、割譲された県だけ新しい所有国の色の斜線。
        22 => {
            let ejp_cjp = {
                peace_scene(app, 3)?;
                (
                    app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?,
                    app.find_top_realm("CJP").ok_or_else(|| "CJP がありません".to_string())?,
                )
            };
            let events = app
                .apply_sim(SimCommand::MakePeace { a: ejp_cjp.0, b: ejp_cjp.1, terms: gsg_core::PeaceTerms::CedeOccupied })
                .map_err(|e| format!("MakePeace failed: {e}"))?
                .events;
            app.report_tick_events(&events);
            app.set_map_mode(gsg_core::MapMode::State);
        }
        // 23. 国名ラベル: 講和後の地図のまま国家モードへ戻し、全体表示にする。
        23 => {
            app.set_map_mode(gsg_core::MapMode::Country);
            app.camera.reset();
            app.selected = ProvinceId(0);
            app.selection.clear();
            app.toast = None;
        }
        // 24. 結果共有カード: 判定で決着させてカードを開く (4 陣営が残る地図に国名)。
        24 => {
            setup(12, app, dir)?;
            let outcome = app.world.match_outcome().copied();
            app.end_screen = crate::session::EndScreen::Dismissed;
            app.camera.reset();
            app.open_share_card(outcome);
        }
        // 25. 初回操作ガイド: シナリオを読み直して EJP で始め、1 枚目を開く
        //     (キャプチャ中は自動では出さないので明示的に開く)。
        25 => {
            app.share_card = None;
            app.restart();
            let ejp = app
                .find_top_realm("EJP")
                .or_else(|| app.top_realms().first().copied())
                .ok_or_else(|| "対局を開始できる陣営がありません".to_string())?;
            app.begin_match(Some(ejp));
            app.toast = None;
            app.toast_pending = None;
            app.guide.input = crate::ui::guide::InputKind::Pointer;
            app.open_guide();
        }
        // 26・27. 2 枚目・3 枚目 (タッチ表記)。
        26 | 27 => {
            app.guide.input = crate::ui::guide::InputKind::Touch;
            app.guide.page = Some(step - 25);
        }
        // 28. メニューの「操作ガイド」行 (メニューを開くとガイドは閉じる)。
        28 => {
            app.guide.input = crate::ui::guide::InputKind::Pointer;
            app.guide.page = None;
            app.menu_open = true;
            app.refresh_saves();
        }
        // 29. 国名ラベル (初期配置): メニューとガイドを閉じ、国家モードで全体表示にする。
        29 => {
            app.menu_open = false;
            app.guide.page = None;
            app.set_map_mode(gsg_core::MapMode::Country);
            app.camera.reset();
            app.selected = ProvinceId(0);
            app.selection.clear();
            app.toast = None;
            app.toast_pending = None;
        }
        // 30. 同じ初期配置を 2 倍に拡大 (本州の中央を中心に)。
        30 => {
            app.camera.reset();
            app.camera.zoom = 2.0;
            app.camera.center_on([0.5, 0.5]);
        }
        // 31. 講和の受諾要因をカードに固定 (外交の窓の右に出る。要因ごとの値と合計・閾値)。
        31 => {
            peace_scene(app, 3)?;
            let (ejp, cjp) = (
                app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?,
                app.find_top_realm("CJP").ok_or_else(|| "CJP がありません".to_string())?,
            );
            let units: Vec<_> = app.world.units().iter().filter(|u| u.owner == cjp).map(|u| u.id).collect();
            for unit in units {
                app.apply_sim(SimCommand::DisbandUnit { unit }).map_err(|e| format!("DisbandUnit failed: {e}"))?;
            }
            app.toast = None;
            app.toast_pending = None;
            app.diplomacy_nav.open(DipPage::Realm(req_realm(app, "CJP")?));
            app.inspect.pin(crate::ui::inspect::InspectPage::Peace {
                proposer: ejp,
                target: cjp,
                terms: gsg_core::PeaceTerms::CedeOccupied,
            });
        }
        // 32. 履歴 3 ページ: 攻撃の内訳 → 「首都陥落」の出どころ → 防御の内訳 (見出し左に ← 戻る)。
        32 => {
            let capital = landmark_scene(app)?;
            stage_capital_fall(app, capital)?;
            let ejp = app.player.ok_or_else(|| "プレイヤー陣営が未設定です".to_string())?;
            app.toast = None;
            app.toast_pending = None;
            let attack = BreakdownState::new(BreakdownTarget::of(ejp, gsg_core::ModifierKind::UnitAttack));
            let b = app.world.modifier_breakdown(ejp, attack.target.target());
            let c = b.contributions.first().ok_or_else(|| "首都陥落の修正値が付いていません".to_string())?;
            app.inspect.pin(InspectPage::Breakdown(attack));
            app.inspect.push(InspectPage::Source { state: attack, modifier: c.modifier.clone(), source: c.source.clone() });
            app.inspect.push(InspectPage::Breakdown(BreakdownState::new(BreakdownTarget::of(ejp, gsg_core::ModifierKind::UnitDefense))));
        }
        // 33. 確認ダイアログの背面の暗幕 (戦争中の相手の国家ビューを開いたまま)。
        33 => {
            peace_scene(app, 3)?;
            app.toast = None;
            app.toast_pending = None;
            app.diplomacy_nav.open(DipPage::Realm(req_realm(app, "CJP")?));
            app.confirm = Some(crate::session::Confirm::Restart);
        }
        // M6 Step 3: 日本 8 地方 (外交有効) の撮影場面 (100〜105)。
        100 => {
            reset_diplomacy_match(app, "KAN")?;
            let (toh, hok) = (req_realm(app, "TOH")?, req_realm(app, "HOK")?);
            app.apply_sim(SimCommand::FormAlliance { a: toh, b: hok })
                .map_err(|e| format!("FormAlliance failed: {e}"))?;
            app.toast = None;
            app.toast_pending = None;
            app.diplomacy_nav.open(DipPage::List);
        }
        101 => {
            stage_kan_hegemony(app, "TOH")?;
            let (kan, chg, shk) = (req_realm(app, "KAN")?, req_realm(app, "CHG")?, req_realm(app, "SHK")?);
            for r in [chg, shk] {
                app.apply_sim(SimCommand::JoinCoalition { realm: r, target: kan })
                    .map_err(|e| format!("JoinCoalition failed: {e}"))?;
            }
            app.toast = None;
            app.toast_pending = None;
            app.diplomacy_nav.open(DipPage::List);
        }
        102 => {
            setup(101, app, dir)?;
            let (toh, kyu) = (req_realm(app, "TOH")?, req_realm(app, "KYU")?);
            app.diplomacy_nav.open(DipPage::Realm(kyu));
            app.inspect.pin(crate::ui::inspect::InspectPage::Alliance { proposer: toh, target: kyu });
        }
        103 => {
            setup(101, app, dir)?;
            let (hok, toh) = (req_realm(app, "HOK")?, req_realm(app, "TOH")?);
            app.diplomacy_nav.close();
            app.inspect.close();
            app.apply_sim(SimCommand::ProposeAlliance { from: hok, to: toh })
                .map_err(|e| format!("ProposeAlliance failed: {e}"))?;
            app.toast = None;
            app.toast_pending = None;
        }
        104 => {
            stage_kan_hegemony(app, "KAN")?;
            let (kan, toh, hok, chg) = (
                req_realm(app, "KAN")?,
                req_realm(app, "TOH")?,
                req_realm(app, "HOK")?,
                req_realm(app, "CHG")?,
            );
            app.apply_sim(SimCommand::FormAlliance { a: toh, b: hok })
                .map_err(|e| format!("FormAlliance failed: {e}"))?;
            for r in [toh, chg] {
                app.apply_sim(SimCommand::JoinCoalition { realm: r, target: kan })
                    .map_err(|e| format!("JoinCoalition failed: {e}"))?;
            }
            app.toast = None;
            app.toast_pending = None;
            app.confirm = Some(crate::session::Confirm::DeclareWar(toh));
        }
        105 => {
            reset_diplomacy_match(app, "KAN")?;
            let (kan, toh) = (req_realm(app, "KAN")?, req_realm(app, "TOH")?);
            app.apply_sim(SimCommand::FormAlliance { a: kan, b: toh })
                .map_err(|e| format!("FormAlliance failed: {e}"))?;
            let prov = app
                .world
                .provinces
                .iter()
                .find(|p| {
                    p.id.0 != 0
                        && p.kind == gsg_core::ProvinceKind::Land
                        && app.world.province_owner(p.id) == toh
                })
                .map(|p| p.id)
                .ok_or_else(|| "TOH の陸地プロヴィンスがありません".to_string())?;
            app.selected = prov;
            app.diplomacy_nav.close();
            app.toast = None;
            app.toast_pending = None;
        }
        // M7b: 外交マップ。TOH から見て、同盟 (HOK)・戦争 (KAN)・停戦 (KYU)、よその戦争 (KYU 対 CHG、KAN 対 SHK)、
        // KAN への包囲網 (CHG・SHK)、占領地 (TOH が占領した KAN の県) が同時にある。
        106 => {
            stage_kan_hegemony(app, "TOH")?;
            let [hok, toh, kan, chg, shk, kyu] = ["HOK", "TOH", "KAN", "CHG", "SHK", "KYU"].map(|t| req_realm(app, t));
            let (hok, toh, kan, chg, shk, kyu) = (hok?, toh?, kan?, chg?, shk?, kyu?);
            let occupied = app
                .world
                .provinces
                .iter()
                .find(|p| p.id.0 != 0 && p.kind == gsg_core::ProvinceKind::Land && app.world.province_owner(p.id) == kan)
                .map(|p| p.id)
                .ok_or_else(|| "KAN の陸地プロヴィンスがありません".to_string())?;
            for command in [
                SimCommand::DeclareWar { a: toh, b: kyu },
                SimCommand::MakePeace { a: toh, b: kyu, terms: gsg_core::PeaceTerms::White },
                SimCommand::JoinCoalition { realm: chg, target: kan },
                SimCommand::JoinCoalition { realm: shk, target: kan },
                SimCommand::DeclareWar { a: toh, b: kan },
                SimCommand::FormAlliance { a: hok, b: toh },
                SimCommand::DeclareWar { a: shk, b: kan },
                SimCommand::DeclareWar { a: kyu, b: chg },
                SimCommand::SetController { province: occupied, realm: toh },
            ] {
                app.apply_sim(command.clone()).map_err(|e| format!("{command:?} failed: {e}"))?;
            }
            app.camera.reset();
            app.toast = None;
            app.toast_pending = None;
            app.set_map_mode(crate::ui::diplomacy_map::MapView::Diplomacy);
        }
        107 => app.diplomacy_legend = Some(true),
        108 => {
            app.diplomacy_legend = None;
            app.camera.reset();
            app.diplomacy_pick = Some(req_realm(app, "CHG")?);
        }
        109 => {
            app.diplomacy_legend = None;
            let shk = req_realm(app, "SHK")?;
            app.focus_realm_camera(shk);
            app.camera.zoom = 2.4;
        }
        // M7b: 外交ルールのないシナリオの外交マップ。EJP が CJP と戦争中、WJP と停戦中、WJP と KYU が戦争中。
        34 => {
            peace_scene(app, 3)?;
            app.camera.reset();
            stage_plain_diplomacy(app, ["EJP", "WJP", "KYU"])?;
        }
        // 架空の大陸など、先頭の 3 陣営で同じ状態を作る。
        110 => {
            let tops = app.top_realms();
            let [a, b, c] = tops.first_chunk::<3>().copied().ok_or_else(|| "陣営が 3 つありません".to_string())?;
            let tag = |r| app.world.realm(r).map(|r| r.tag.clone()).unwrap_or_default();
            let tags = [tag(a), tag(b), tag(c)];
            app.restart();
            app.begin_match(Some(a));
            app.camera.reset();
            stage_plain_diplomacy(app, [&tags[0], &tags[1], &tags[2]])?;
        }
        // M7c-2: 数値の一覧・内訳・修正値の理由。戦争が続いて条件つきの修正値が効き始めたところ。
        200 => {
            stat_scene(app)?;
        }
        201 => {
            let (province, _) = stat_scene(app)?;
            app.inspect.pin(InspectPage::Stats { province });
        }
        202 | 203 => {
            let (province, state) = stat_scene(app)?;
            app.inspect.pin(InspectPage::Stats { province });
            app.inspect.push(InspectPage::Breakdown(state));
            if step == 203 {
                let c = stat_contribution(app, state).ok_or_else(|| "寄与がありません".to_string())?;
                app.inspect.push(InspectPage::Source { state, modifier: c.0, source: c.1 });
            }
        }
        // 国家ビュー (プロトタイプ。EJP が CJP と戦争中)。35: 一覧、36: 交戦中、37: 中立、38: 停戦中、39: 自国、40: 外交マップ上。
        35..=40 => {
            peace_scene(app, 3)?;
            let (ejp, cjp, wjp) = (req_realm(app, "EJP")?, req_realm(app, "CJP")?, req_realm(app, "WJP")?);
            app.inspect.close();
            app.confirm = None;
            if step == 38 {
                app.apply_sim(SimCommand::MakePeace { a: ejp, b: cjp, terms: gsg_core::PeaceTerms::White })
                    .map_err(|e| format!("MakePeace failed: {e}"))?;
            }
            app.toast = None;
            app.toast_pending = None;
            app.set_map_mode(gsg_core::MapMode::Country);
            if step == 40 {
                app.camera.reset();
                app.set_map_mode(crate::ui::diplomacy_map::MapView::Diplomacy);
            }
            app.diplomacy_nav.open(match step {
                35 => DipPage::List,
                37 => DipPage::Realm(wjp),
                39 => DipPage::Realm(ejp),
                _ => DipPage::Realm(cjp),
            });
        }
        // 国家ビュー (日本 8 地方)。
        120..=126 => nation_scene(app, step)?,
        300..=308 => project_scene(app, step)?,
        400..=405 => building_scene(app, step)?,
        // 架空の大陸などの開発者モード (内部 ID と隣接線)。
        10 => {
            app.ui_mode = crate::ui::UiMode::Developer;
            app.show_adjacency_overlay = true;
            app.selected = ProvinceId(1);
        }
        _ => {}
    }
    Ok(())
}

/// 300: 交戦中の一覧 / 301: 最後のタブ / 302: 進行中の詳細 / 303: 中止の確認 / 304: 占領で停止中 / 305: 県パネル /
/// 306: 県から開いた一覧 / 307: 国家ビュー / 308: 速さの内訳。
fn project_scene(app: &mut GsgApp, step: usize) -> Result<(), String> {
    use crate::ui::projects::{Page, Place};
    use gsg_core::{ProjectTarget, ProjectTargetType};
    let tops = app.top_realms();
    let [me, foe] = tops.first_chunk::<2>().copied().ok_or_else(|| "陣営が 2 つありません".to_string())?;
    app.restart();
    app.guide.seen = true;
    app.begin_match(Some(me));
    app.camera.reset();
    app.inspect.close();
    app.confirm = None;
    app.selected = ProvinceId(0);
    let capital = own_capital(app)
        .or_else(|| app.world.provinces.iter().find(|p| p.id.0 != 0 && p.controller == Some(me)).map(|p| p.id))
        .ok_or_else(|| "プレイヤーの県がありません".to_string())?;
    let data = app.world.projects();
    let first = |kind| data.projects().iter().position(|p| p.target_type == kind);
    let (state, plain) = (first(ProjectTargetType::State), first(ProjectTargetType::None));
    let state = state.ok_or_else(|| "ステートが対象のものがありません".to_string())?;
    let plain = plain.ok_or_else(|| "対象の無いものがありません".to_string())?;
    let last_tab = data.groups().len() - 1;
    let here = ProjectTarget::State(app.world.province(capital).and_then(|p| p.state_id).ok_or("ステートがありません")?);
    if step != 306 {
        app.start_project(state, here);
        app.start_project(plain, ProjectTarget::None);
        for _ in 0..24 {
            app.world.step();
        }
    }
    if step == 300 {
        for &b in tops.iter().skip(1) {
            app.apply_sim(SimCommand::DeclareWar { a: me, b }).map_err(|e| format!("DeclareWar failed: {e}"))?;
        }
    }
    match step {
        300 => app.project_nav.tab = 0,
        301 => app.project_nav.tab = last_tab,
        304 => {
            app.apply_sim(SimCommand::DeclareWar { a: me, b: foe }).map_err(|e| format!("DeclareWar failed: {e}"))?;
            app.apply_sim(SimCommand::SetController { province: capital, realm: foe }).map_err(|e| format!("SetController failed: {e}"))?;
            app.project_nav.tab = 0;
        }
        305 => app.selected = capital,
        307 => app.diplomacy_nav.open(DipPage::Realm(foe)),
        _ => {}
    }
    match step {
        300 | 301 | 304 => app.project_nav.open(Page::List),
        302 | 303 | 308 => app.project_nav.open(Page::Detail { project: state, target: here }),
        306 => app.project_nav.open(Page::Place(Place::Province(capital))),
        _ => {}
    }
    if step == 303 {
        app.confirm = Some(Confirm::CancelProject { project: state, target: here });
    }
    if step == 308 {
        if let Some(page) = crate::ui::breakdown::project_speed_page(&app.world, me, state, here, app.ui_mode) {
            app.inspect.pin(page);
        }
    }
    app.notices.clear();
    Ok(())
}

/// 400: 県パネル / 401: 施設の一覧 / 402: 要塞 (県の施設) の説明 / 403: 一部占領の一覧 / 404: 転換の「完了時」/
/// 405: 県から開いた始められるものの一覧。首都のステートで建設と転換を進めた状態にする。
fn building_scene(app: &mut GsgApp, step: usize) -> Result<(), String> {
    use crate::ui::projects::{Page, Place};
    use gsg_core::{ModifierPlace, ProjectTarget, ProjectTargetType};
    let tops = app.top_realms();
    let [me, foe] = tops.first_chunk::<2>().copied().ok_or_else(|| "陣営が 2 つありません".to_string())?;
    app.restart();
    app.guide.seen = true;
    app.begin_match(Some(me));
    app.camera.reset();
    app.inspect.close();
    app.confirm = None;
    app.project_nav.close();
    let capital = own_capital(app).ok_or_else(|| "首都がありません".to_string())?;
    let state = app.world.province(capital).and_then(|p| p.state_id).ok_or("ステートがありません")?;
    let data = app.world.projects();
    let find = |f: &dyn Fn(&gsg_core::Project) -> bool| data.projects().iter().position(f);
    let build = find(&|p| p.target_type == ProjectTargetType::State && p.builds.is_some() && p.removes.is_none());
    let convert = find(&|p| p.target_type == ProjectTargetType::State && p.builds.is_some() && p.removes.is_some());
    let build = build.ok_or_else(|| "施設を建てるものがありません".to_string())?;
    let convert = convert.ok_or_else(|| "施設を転換するものがありません".to_string())?;
    let here = ProjectTarget::State(state);
    app.start_project(build, here);
    app.start_project(convert, here);
    for _ in 0..24 {
        app.world.step();
    }
    app.selected = capital;
    if step == 403 {
        let other = app
            .world
            .state(state)
            .and_then(|s| s.provinces.iter().copied().find(|&p| p != capital))
            .ok_or_else(|| "首都のステートに県が 1 つしかありません".to_string())?;
        app.apply_sim(SimCommand::DeclareWar { a: me, b: foe }).map_err(|e| format!("DeclareWar failed: {e}"))?;
        app.apply_sim(SimCommand::SetController { province: other, realm: foe }).map_err(|e| format!("SetController failed: {e}"))?;
    }
    match step {
        401 | 403 => app.inspect.pin(InspectPage::Buildings { province: capital, player: Some(me) }),
        402 => {
            let place = ModifierPlace::Province(capital);
            let fort = app.world.place_buildings(place).first().map(|b| b.building).ok_or("県の施設がありません")?;
            app.inspect.pin(InspectPage::Buildings { province: capital, player: Some(me) });
            app.inspect.push(InspectPage::Building { province: capital, place, building: fort });
        }
        404 => app.project_nav.open(Page::Detail { project: convert, target: here }),
        405 => app.project_nav.open(Page::Place(Place::Province(capital))),
        _ => {}
    }
    app.notices.clear();
    Ok(())
}

/// 120: 中立 / 121: 交戦中 + 包囲網に加盟中 (最も混む) / 122: 同盟中 / 123: 停戦中 / 124: 自国 / 125: 外交マップ上 /
/// 126: 包囲網に参加できる。自国は TOH。
fn nation_scene(app: &mut GsgApp, step: usize) -> Result<(), String> {
    if matches!(step, 121 | 124 | 125 | 126) {
        stage_kan_hegemony(app, "TOH")?;
    } else {
        reset_diplomacy_match(app, "TOH")?;
    }
    app.set_map_mode(gsg_core::MapMode::Country);
    app.diplomacy_legend = None;
    let [hok, toh, kan, chg, shk, kyu, kin] = ["HOK", "TOH", "KAN", "CHG", "SHK", "KYU", "KIN"].map(|t| req_realm(app, t));
    let (hok, toh, kan, chg, shk, kyu, kin) = (hok?, toh?, kan?, chg?, shk?, kyu?, kin?);
    let commands = match step {
        121 | 124 | 125 => vec![
            SimCommand::DeclareWar { a: toh, b: kyu },
            SimCommand::MakePeace { a: toh, b: kyu, terms: gsg_core::PeaceTerms::White },
            SimCommand::FormAlliance { a: hok, b: toh },
            SimCommand::JoinCoalition { realm: chg, target: kan },
            SimCommand::JoinCoalition { realm: shk, target: kan },
            SimCommand::JoinCoalition { realm: toh, target: kan },
            SimCommand::DeclareWar { a: toh, b: kan },
        ],
        122 => vec![SimCommand::FormAlliance { a: toh, b: hok }],
        123 => vec![
            SimCommand::DeclareWar { a: toh, b: kyu },
            SimCommand::MakePeace { a: toh, b: kyu, terms: gsg_core::PeaceTerms::White },
        ],
        126 => vec![SimCommand::JoinCoalition { realm: chg, target: kan }],
        _ => Vec::new(),
    };
    for command in commands {
        app.apply_sim(command.clone()).map_err(|e| format!("{command:?} failed: {e}"))?;
    }
    app.camera.reset();
    app.toast = None;
    app.toast_pending = None;
    if step == 125 {
        app.set_map_mode(crate::ui::diplomacy_map::MapView::Diplomacy);
    }
    app.diplomacy_nav.open(DipPage::Realm(match step {
        120 => kin,
        122 => hok,
        123 => kyu,
        124 => toh,
        _ => kan,
    }));
    Ok(())
}

// ---------------------------------------------------------------------------
// PNG (圧縮エンコード: `image` クレート)
// ---------------------------------------------------------------------------

fn write_png(path: &Path, img: &egui::ColorImage) -> Result<(), String> {
    let [w, h] = img.resolution();
    let rgba: &[u8] = img.as_raw();
    let bytes = encode_png(w as u32, h as u32, rgba)?;
    std::fs::write(path, bytes).map_err(|e| format!("{e}"))
}

fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(rgba, w, h, ExtendedColorType::Rgba8)
        .map_err(|e| format!("PNG エンコードに失敗しました: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{japan_app, TestTempDir};

    #[test]
    fn png_encodes_compressed_rgba_and_decodes_cleanly() {
        let (w, h) = (128u32, 128u32);
        let mut raw = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            raw.extend_from_slice(&[24, 48, 84, 255]);
        }
        let png = encode_png(w, h, &raw).unwrap();
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert!(png.len() < raw.len() / 8, "圧縮されていること: {} vs {}", png.len(), raw.len());
        let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (w, h));
        assert_eq!(decoded.as_raw(), &raw);
    }

    #[test]
    fn capture_setup_fails_on_legacy_assets_lacking_cjp_or_victory_rules() {
        let mut app = japan_app();
        let dir = TestTempDir::new("gsg_cap_fail");
        assert!(setup(4, &mut app, &dir).is_err(), "CJP の無い旧 assets では戦況場面が失敗する");
        app.begin_match(app.find_top_realm("EJP"));
        assert!(setup(6, &mut app, &dir).is_err(), "勝利条件の無い旧 assets では終局場面が失敗する");
    }
}
