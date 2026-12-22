//! M7d-1 Step 4: 日数のかかる仕事の画面の流れのテスト。
//!
//! 同梱シナリオには定義が無いので、試作シナリオを一時フォルダへ写して `projects.json` と文言を足す
//! (`assets/` は書き換えない)。
use std::path::Path;
use std::sync::Arc;

use eframe::egui::{self, Pos2, Rect};
use gsg_core::{ProjectTarget, ProvinceId, ProvinceKind, RealmId, SimCommand, StateId, WorldEvent};

use super::landmark_tests::{copy_dir, frame_sized, tap, COMPACT, DESKTOP};
use super::*;
use crate::session::Phase;
use crate::ui::hud;
use crate::ui::nation_view::DipPage;
use crate::ui::{self, screens, UiMode};
use crate::session::Confirm;
use crate::tests::TestTempDir;
use crate::ui::loc::{self, Lang};
use crate::ui::projects::{self, Page, Place};

const PROJECTS: &str = r#"{
  "groups": [
    { "id": "construction", "slots": 1 },
    { "id": "research", "slots": 1 },
    { "id": "politics", "slots": 1 }
  ],
  "projects": [
    { "id": "factory", "group": "construction", "target_type": "state", "work": 120, "cost": 30, "refund_permille": 500,
      "speed": 2,
      "on_complete": [ { "effect": "set_variable", "variable": "state.factories", "value": "state.factories + 1" } ] },
    { "id": "fort", "group": "construction", "target_type": "province", "work": 3, "cost": 10 },
    { "id": "metal", "group": "research", "work": 3, "once": true, "cost": 20 },
    { "id": "steel", "group": "research", "work": 90, "once": true,
      "available": "realm.project_done_count.metal > 0" },
    { "id": "justify", "group": "politics", "target_type": "realm", "work": 20, "cost": 10 }
  ]
}"#;

const NAMES_JA: &[(&str, &str)] = &[
    ("project_group.construction", "建設"),
    ("project_group.research", "研究"),
    ("project_group.politics", "政治"),
    ("project.factory", "工場の建設"),
    ("project.factory.desc", "地方に工場を 1 つ足します。"),
    ("project.fort", "要塞の建設"),
    ("project.metal", "基礎冶金"),
    ("project.steel", "製鋼"),
    ("project.justify", "戦争の正当化"),
];

const NAMES_EN: &[(&str, &str)] = &[
    ("project_group.construction", "Construction"),
    ("project_group.research", "Research"),
    ("project_group.politics", "Politics"),
    ("project.factory", "Build a factory"),
    ("project.factory.desc", "Adds one factory to the region."),
    ("project.fort", "Build a fort"),
    ("project.metal", "Basic metallurgy"),
    ("project.steel", "Steelmaking"),
    ("project.justify", "Justify war"),
];

struct Fx {
    app: GsgApp,
    _dir: TestTempDir,
    me: RealmId,
    other: RealmId,
    capital: ProvinceId,
    state: StateId,
}

fn merge_loc(path: &Path, names: &[(&str, &str)]) {
    let mut table: std::collections::BTreeMap<String, String> =
        std::fs::read_to_string(path).ok().map(|s| serde_json::from_str(&s).unwrap()).unwrap_or_default();
    table.extend(names.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    std::fs::write(path, serde_json::to_string(&table).unwrap()).unwrap();
}

fn fixture(name: &str, lang: Lang) -> Fx {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype");
    let dir = TestTempDir::new(&format!("gsg_projects_{name}"));
    for sub in ["data", "map", "loc", "gfx"] {
        copy_dir(&src.join(sub), &dir.join(sub));
    }
    std::fs::write(dir.join("data/projects.json"), PROJECTS).unwrap();
    std::fs::write(
        dir.join("data/variables.json"),
        r#"{ "variables": [
            { "name": "realm.war_weariness", "type": "fixed", "default": 0, "min": 0, "max": 100 },
            { "name": "state.factories", "type": "fixed", "min": 0 }
        ] }"#,
    )
    .unwrap();
    let realms = dir.join("data/realms.json");
    let text = std::fs::read_to_string(&realms).unwrap().replace("\"stockpile\": 0", "\"stockpile\": 200");
    std::fs::write(&realms, text).unwrap();
    merge_loc(&dir.join("loc/ja.json"), NAMES_JA);
    merge_loc(&dir.join("loc/en.json"), NAMES_EN);

    let mut app = crate::tests::make_test_app();
    app.world = gsg_core::load_from_dir(&dir).unwrap_or_else(|e| panic!("{e}"));
    app.assets_dir = Some(dir.0.clone());
    app.phase = Phase::NationSelect;
    app.saves_dir = std::env::temp_dir().join(format!("gsg_projects_saves_{name}_{}", std::process::id()));
    app.lang = lang;
    app.lang_override = Some(lang);
    app.reload_loc_table(false);
    let me = realm(&app, "EJP");
    let other = realm(&app, "CJP");
    app.begin_match(Some(me));
    app.guide.page = None;
    let capital = app
        .world
        .provinces
        .iter()
        .find(|p| p.controller == Some(me) && app.world.province_has_tag(p.id, "capital"))
        .unwrap()
        .id;
    let state = app.world.province(capital).unwrap().state_id.unwrap();
    app.selected = ProvinceId(0);
    app.selection.clear();
    Fx { app, _dir: dir, me, other, capital, state }
}

fn realm(app: &GsgApp, tag: &str) -> RealmId {
    app.world.realms.iter().find(|r| r.tag == tag).unwrap().id
}

fn index(fx: &Fx, id: &str) -> usize {
    fx.app.world.projects().index(id).unwrap()
}

fn ui_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    ctx
}

fn texts(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, t: &mut f64) -> Vec<(String, Rect)> {
    let mut out = Vec::new();
    for _ in 0..3 {
        *t += 0.05;
        out = frame_sized(ctx, app, size, vec![], *t);
    }
    out
}

fn area_texts(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, id: egui::Id, t: &mut f64) -> String {
    let all = texts(ctx, app, size, t);
    let rect = ctx.memory(|m| m.area_rect(id)).expect("領域がある");
    all.iter().filter(|(_, r)| rect.contains(r.center())).map(|(s, _)| s.as_str()).collect::<Vec<_>>().join("\n")
}

fn window(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, t: &mut f64) -> String {
    area_texts(ctx, app, size, projects::popup_id(), t)
}

fn has_line(text: &str, line: &str) -> bool {
    text.lines().any(|l| l == line)
}

/// `id` の領域の中の、文字が `needle` と一致するところをタップする。
fn tap_in(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, id: egui::Id, needle: &str, t: &mut f64) {
    let all = texts(ctx, app, size, t);
    let rect = ctx.memory(|m| m.area_rect(id)).expect("領域がある");
    let hit = all
        .iter()
        .find(|(s, r)| s == needle && rect.contains(r.center()))
        .unwrap_or_else(|| panic!("`{needle}` がない: {:?}", all.iter().map(|(s, _)| s).collect::<Vec<_>>()));
    tap(ctx, app, size, hit.1.center(), t);
}

fn tap_window(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, needle: &str, t: &mut f64) {
    tap_in(ctx, app, size, projects::popup_id(), needle, t);
}

fn top_button(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, t: &mut f64) {
    texts(ctx, app, size, t);
    let rect = hud::hud_cell_rect(ctx, "tl_projects").expect("上端のボタン");
    tap(ctx, app, size, rect.center(), t);
}

fn visible(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.memory(|m| m.areas().is_visible(&egui::LayerId::new(egui::Order::Foreground, id)))
}

fn run_days(app: &mut GsgApp, days: u64) -> Vec<WorldEvent> {
    let mut events = Vec::new();
    for _ in 0..days * 24 {
        events.extend(app.world.step());
    }
    events
}

fn occupy(app: &mut GsgApp, province: ProvinceId, by: RealmId) {
    app.apply_sim(SimCommand::SetController { province, realm: by }).unwrap();
}

/// 全陣営の AI を止める (テストの間に状況が変わらないように)。
fn freeze(fx: &mut Fx) {
    let ids: Vec<RealmId> = fx.app.world.realms.iter().filter(|r| r.id.0 != 0).map(|r| r.id).collect();
    for r in ids {
        let _ = fx.app.apply_sim(SimCommand::SetRealmAi { realm: r, enabled: false });
    }
}

#[test]
fn scenarios_without_definitions_show_nothing_new() {
    let ctx = ui_ctx();
    let mut app = crate::tests::make_test_app();
    app.world = gsg_core::load_from_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype")).unwrap();
    app.phase = Phase::NationSelect;
    let me = realm(&app, "EJP");
    app.begin_match(Some(me));
    app.guide.page = None;
    assert!(app.top_bar_state().projects.is_none());
    let capital = app.world.provinces.iter().find(|p| p.controller == Some(me)).unwrap().id;
    assert_eq!(projects::province_counts(&app.world, Some(me), capital), None);
    assert_eq!(projects::realm_counts(&app.world, me, realm(&app, "CJP")), None);
    let mut t = 1.0;
    texts(&ctx, &mut app, DESKTOP, &mut t);
    assert!(hud::hud_cell_rect(&ctx, "tl_projects").is_none());
}

#[test]
fn top_button_opens_tabs_and_a_job_is_started_watched_and_stopped_by_taps() {
    let ctx = ui_ctx();
    let mut fx = fixture("taps", Lang::Ja);
    let mut t = 1.0;
    assert_eq!(fx.app.top_bar_state().projects, Some(("建設".to_string(), 0)));
    top_button(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert_eq!(fx.app.project_nav.page(), Some(Page::List));
    let text = window(&ctx, &mut fx.app, DESKTOP, &mut t);
    for line in ["建設", "研究", "政治", "0 / 1", "始められるもの", "地図で県を選んで始めます", "工場の建設", "要塞の建設"] {
        assert!(has_line(&text, line), "{line}:\n{text}");
    }
    assert!(!text.contains("プロジェクト"), "{text}");

    // 研究タブ。前提の無いものは始められ、前提つきは理由が出る。
    tap_window(&ctx, &mut fx.app, DESKTOP, "研究", &mut t);
    assert_eq!(fx.app.project_nav.tab, 1);
    let text = window(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert!(has_line(&text, "条件を満たしていません"), "{text}");
    tap_window(&ctx, &mut fx.app, DESKTOP, "基礎冶金", &mut t);
    let text = window(&ctx, &mut fx.app, DESKTOP, &mut t);
    for line in ["期間", "3日", "費用", "始める"] {
        assert!(has_line(&text, line), "{line}:\n{text}");
    }
    let before = fx.app.world.stockpile_of(fx.me, gsg_core::ResourceId::MAIN);
    tap_window(&ctx, &mut fx.app, DESKTOP, "始める", &mut t);
    assert_eq!(fx.app.project_nav.page(), Some(Page::List), "始めると一覧に戻る");
    let metal = index(&fx, "metal");
    assert_eq!(fx.app.world.project_active_count(fx.me, metal), 1);
    assert!(fx.app.world.stockpile_of(fx.me, gsg_core::ResourceId::MAIN) < before);
    assert_eq!(fx.app.top_bar_state().projects, Some(("建設".to_string(), 1)));

    // 枠が埋まると、次の研究は始められない。
    let text = window(&ctx, &mut fx.app, DESKTOP, &mut t);
    for line in ["進行中", "基礎冶金", "3日", "1 / 1", "枠が空いていません"] {
        assert!(has_line(&text, line), "{line}:\n{text}");
    }

    // 対象を選ぶ前のものも、枠が埋まっていれば理由を出し、県を選ぶ案内は出さない。
    let mut fx2 = fixture("full", Lang::Ja);
    let (factory, state) = (index(&fx2, "factory"), fx2.state);
    fx2.app.start_project(factory, ProjectTarget::State(state));
    top_button(&ctx, &mut fx2.app, DESKTOP, &mut t);
    let text = window(&ctx, &mut fx2.app, DESKTOP, &mut t);
    assert!(has_line(&text, "枠が空いていません") && !text.contains("選んで始めます"), "{text}");

    // 詳細 → やめる → 返金を示す確認 → 戻る → もう一度やめる → 中止する。
    tap_window(&ctx, &mut fx.app, DESKTOP, "基礎冶金", &mut t);
    let text = window(&ctx, &mut fx.app, DESKTOP, &mut t);
    for line in ["残り", "1日の進み", "やめると戻る", "なし", "やめる"] {
        assert!(has_line(&text, line), "{line}:\n{text}");
    }
    tap_window(&ctx, &mut fx.app, DESKTOP, "やめる", &mut t);
    assert_eq!(fx.app.confirm, Some(Confirm::CancelProject { project: metal, target: ProjectTarget::None }));
    let text = area_texts(&ctx, &mut fx.app, DESKTOP, screens::confirm_id(), &mut t);
    assert!(text.contains("費用は戻りません。") && has_line(&text, "中止する") && has_line(&text, "戻る"), "{text}");
    tap_in(&ctx, &mut fx.app, DESKTOP, screens::confirm_id(), "戻る", &mut t);
    assert_eq!(fx.app.world.project_active_count(fx.me, metal), 1);
    tap_window(&ctx, &mut fx.app, DESKTOP, "やめる", &mut t);
    tap_in(&ctx, &mut fx.app, DESKTOP, screens::confirm_id(), "中止する", &mut t);
    assert_eq!(fx.app.world.project_active_count(fx.me, metal), 0);
    assert_eq!(fx.app.project_nav.page(), Some(Page::List));
}

#[test]
fn a_refund_is_shown_before_stopping_and_stopping_works_after_the_match_ends() {
    let mut fx = fixture("refund", Lang::Ja);
    let factory = index(&fx, "factory");
    let target = ProjectTarget::State(fx.state);
    fx.app.start_project(factory, target);
    assert_eq!(fx.app.world.project_active_count(fx.me, factory), 1);
    let body = projects::cancel_confirm_body(&fx.app.world, factory, target, fx.app.ui_mode);
    assert!(body.contains("戻る費用: 物資 15.0"), "{body}");
    // ほかの陣営を全部取って決着させる。
    let others: Vec<(ProvinceId, RealmId)> = fx
        .app
        .world
        .provinces
        .iter()
        .filter(|p| p.kind == ProvinceKind::Land && p.controller != Some(fx.me))
        .map(|p| (p.id, p.controller.unwrap_or(RealmId(0))))
        .collect();
    for (p, _) in others {
        occupy(&mut fx.app, p, fx.me);
    }
    run_days(&mut fx.app, 1);
    assert!(fx.app.world.match_outcome().is_some(), "決着していない");
    let before = fx.app.world.stockpile_of(fx.me, gsg_core::ResourceId::MAIN);
    fx.app.cancel_project(factory, target);
    assert_eq!(fx.app.world.project_active_count(fx.me, factory), 0);
    assert!(fx.app.world.stockpile_of(fx.me, gsg_core::ResourceId::MAIN) > before);
}

#[test]
fn occupation_marks_the_tab_and_the_row_as_paused_with_the_reason() {
    let ctx = ui_ctx();
    let mut fx = fixture("paused", Lang::Ja);
    freeze(&mut fx);
    let factory = index(&fx, "factory");
    fx.app.start_project(factory, ProjectTarget::State(fx.state));
    occupy(&mut fx.app, fx.capital, fx.other);
    let mut t = 1.0;
    top_button(&ctx, &mut fx.app, DESKTOP, &mut t);
    let text = window(&ctx, &mut fx.app, DESKTOP, &mut t);
    let place = ui::province_display(&fx.app.world, fx.capital, fx.app.ui_mode);
    assert!(has_line(&text, "停止中"), "{text}");
    assert!(has_line(&text, &format!("{place}が占領されています")), "{text}");
    occupy(&mut fx.app, fx.capital, fx.me);
    let text = window(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert!(!has_line(&text, "停止中") && has_line(&text, "60日"), "取り返すと続きから:\n{text}");
}

#[test]
fn province_panel_row_opens_only_jobs_for_that_place() {
    for size in [DESKTOP, COMPACT] {
        let ctx = ui_ctx();
        let mut fx = fixture(if size == COMPACT { "place_c" } else { "place" }, Lang::Ja);
        fx.app.selected = fx.capital;
        let mut t = 1.0;
        assert_eq!(projects::province_counts(&fx.app.world, Some(fx.me), fx.capital), Some((0, 2)));
        let panel = area_texts(&ctx, &mut fx.app, size, hud::province_panel_id(), &mut t);
        assert!(has_line(&panel, "建設") && has_line(&panel, "2 件"), "{panel}");
        let rect = ctx.memory(|m| m.area_rect(hud::province_panel_id())).unwrap();
        assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(rect), "{size:?}: 県パネル {rect:?} がはみ出している");
        tap_in(&ctx, &mut fx.app, size, hud::province_panel_id(), "2 件", &mut t);
        assert_eq!(fx.app.project_nav.page(), Some(Page::Place(Place::Province(fx.capital))));
        assert!(!visible(&ctx, hud::diplomacy_popup_id()));
        assert!(!layer_visible(&ctx, egui::Order::Middle, hud::province_panel_id()), "窓の間は県パネルを出さない");
        let text = window(&ctx, &mut fx.app, size, &mut t);
        assert!(has_line(&text, "工場の建設") && has_line(&text, "要塞の建設"), "{text}");
        assert!(!has_line(&text, "基礎冶金") && !has_line(&text, "戦争の正当化"), "{text}");
        tap_window(&ctx, &mut fx.app, size, "工場の建設", &mut t);
        tap_window(&ctx, &mut fx.app, size, "始める", &mut t);
        assert_eq!(fx.app.project_nav.page(), Some(Page::Place(Place::Province(fx.capital))));
        let factory = index(&fx, "factory");
        assert_eq!(fx.app.world.project_active_count(fx.me, factory), 1);
        let text = window(&ctx, &mut fx.app, size, &mut t);
        assert!(has_line(&text, "進行中") && has_line(&text, "60日"), "{text}");
        // 閉じると県パネルに戻り、行は進行中の数になる。
        tap_window_close(&ctx, &mut fx.app, size, &mut t);
        let panel = area_texts(&ctx, &mut fx.app, size, hud::province_panel_id(), &mut t);
        assert!(has_line(&panel, "進行中 1"), "{panel}");
        // 他国の県には行が無い。
        let theirs = fx.app.world.provinces.iter().find(|p| p.controller == Some(fx.other)).unwrap().id;
        assert_eq!(projects::province_counts(&fx.app.world, Some(fx.me), theirs), None);
    }
}

fn tap_window_close(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, t: &mut f64) {
    texts(ctx, app, size, t);
    let rect = ctx.memory(|m| m.area_rect(projects::popup_id())).unwrap();
    tap(ctx, app, size, Pos2::new(rect.right() - 18.0, rect.top() + 18.0), t);
    assert!(!app.project_nav.is_open());
}

fn layer_visible(ctx: &egui::Context, order: egui::Order, id: egui::Id) -> bool {
    ctx.memory(|m| m.areas().is_visible(&egui::LayerId::new(order, id)))
}

#[test]
fn nation_view_row_opens_the_jobs_against_that_realm_and_back_returns() {
    let ctx = ui_ctx();
    let mut fx = fixture("nation", Lang::Ja);
    let mut t = 1.0;
    fx.app.diplomacy_nav.open(DipPage::Realm(fx.other));
    let view = area_texts(&ctx, &mut fx.app, DESKTOP, hud::diplomacy_popup_id(), &mut t);
    assert!(view.lines().any(|l| l == "建設  1 件"), "{view}");
    tap_in(&ctx, &mut fx.app, DESKTOP, hud::diplomacy_popup_id(), "建設  1 件", &mut t);
    assert_eq!(fx.app.project_nav.page(), Some(Page::Place(Place::Realm(fx.other))));
    assert!(!fx.app.diplomacy_nav.is_open());
    let text = window(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert!(has_line(&text, "戦争の正当化") && !has_line(&text, "工場の建設"), "{text}");
    tap_window(&ctx, &mut fx.app, DESKTOP, "戦争の正当化", &mut t);
    tap_window(&ctx, &mut fx.app, DESKTOP, "始める", &mut t);
    let justify = index(&fx, "justify");
    assert_eq!(fx.app.world.project_active_count(fx.me, justify), 1);
    // 戻る (見出し左) で国家ビューへ。
    let rect = ctx.memory(|m| m.area_rect(projects::popup_id())).unwrap();
    tap(&ctx, &mut fx.app, DESKTOP, Pos2::new(rect.left() + 18.0, rect.top() + 18.0), &mut t);
    assert!(!fx.app.project_nav.is_open());
    assert_eq!(fx.app.diplomacy_nav.page(), Some(DipPage::Realm(fx.other)));
    let view = area_texts(&ctx, &mut fx.app, DESKTOP, hud::diplomacy_popup_id(), &mut t);
    assert!(view.lines().any(|l| l == "建設  進行中 1"), "{view}");
    // 自国には行が無い。
    fx.app.diplomacy_nav.open(DipPage::Realm(fx.me));
    let view = area_texts(&ctx, &mut fx.app, DESKTOP, hud::diplomacy_popup_id(), &mut t);
    assert!(!view.lines().any(|l| l.starts_with("建設  ")), "{view}");
}

#[test]
fn only_own_completions_and_lost_targets_are_announced() {
    let mut fx = fixture("notes", Lang::Ja);
    freeze(&mut fx);
    let (metal, fort) = (index(&fx, "metal"), index(&fx, "fort"));
    fx.app.start_project(metal, ProjectTarget::None);
    let target = ProjectTarget::Province(fx.capital);
    fx.app.start_project(fort, target);
    let other = fx.other;
    let theirs = SimCommand::StartProject { realm: other, project: "metal".into(), target: ProjectTarget::None };
    fx.app.apply_sim(theirs).unwrap();
    fx.app.notices.clear();
    let events = run_days(&mut fx.app, 4);
    fx.app.report_tick_events(&events);
    // 同じ日の完了は id の順。
    let notes: Vec<&str> = fx.app.notices.iter().map(|n| n.text.as_str()).filter(|n| n.contains("完了")).collect();
    let fort_place = ui::province_display(&fx.app.world, fx.capital, UiMode::Player);
    assert_eq!(notes, [&format!("要塞の建設（{fort_place}）が完了しました"), "基礎冶金が完了しました"]);

    // 対象を失う。
    fx.app.start_project(fort, target);
    let state = fx.state;
    fx.app.apply_sim(SimCommand::SetOwner { state, realm: other }).unwrap();
    fx.app.notices.clear();
    let events = run_days(&mut fx.app, 1);
    fx.app.report_tick_events(&events);
    let lost: Vec<_> = fx.app.notices.iter().filter(|n| n.text.contains("中止になりました")).collect();
    assert_eq!(lost.len(), 1, "{:?}", fx.app.notices);
    assert!(lost[0].error);
}

#[test]
fn map_clicks_escape_and_other_popups_close_the_window() {
    let ctx = ui_ctx();
    let mut fx = fixture("close", Lang::Ja);
    let mut t = 1.0;
    top_button(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert!(fx.app.project_nav.is_open());
    top_button(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert!(!fx.app.project_nav.is_open(), "もう一度押すと閉じる");
    top_button(&ctx, &mut fx.app, DESKTOP, &mut t);
    fx.app.open_diplomacy(&ctx, DipPage::List);
    assert!(!fx.app.project_nav.is_open(), "外交と同時には開かない");
    top_button(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert!(!fx.app.diplomacy_nav.is_open());
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![crate::tests::key(egui::Key::Escape)], t + 0.05);
    assert!(!fx.app.project_nav.is_open());
    top_button(&ctx, &mut fx.app, DESKTOP, &mut t);
    let pos = Pos2::new(DESKTOP.x - 150.0, DESKTOP.y * 0.5);
    tap(&ctx, &mut fx.app, DESKTOP, pos, &mut t);
    assert!(!fx.app.project_nav.is_open(), "地図を押すと閉じる");
}

#[test]
fn every_screen_fits_on_the_phone_in_both_languages() {
    for lang in [Lang::Ja, Lang::En] {
        let ctx = ui_ctx();
        let mut fx = fixture(if lang == Lang::En { "fit_en" } else { "fit_ja" }, lang);
        freeze(&mut fx);
        let (factory, metal) = (index(&fx, "factory"), index(&fx, "metal"));
        fx.app.start_project(factory, ProjectTarget::State(fx.state));
        fx.app.start_project(metal, ProjectTarget::None);
        occupy(&mut fx.app, fx.capital, fx.other);
        let mut t = 1.0;
        let screen = Rect::from_min_size(Pos2::ZERO, COMPACT);

        let pages = [
            Page::List,
            Page::Detail { project: factory, target: ProjectTarget::State(fx.state) },
            Page::Detail { project: metal, target: ProjectTarget::None },
            Page::Place(Place::Province(fx.capital)),
            Page::Place(Place::Realm(fx.other)),
        ];
        for page in pages {
            fx.app.project_nav.open(page);
            let all = texts(&ctx, &mut fx.app, COMPACT, &mut t);
            let rect = ctx.memory(|m| m.area_rect(projects::popup_id())).unwrap();
            assert!(screen.contains_rect(rect), "{lang:?} {page:?}: {rect:?}");
            // 見えている文字は窓の横幅に収まる。
            // 1 文字ずつ置く地図の国名は、窓の下に敷かれているので除く。
            for (s, r) in all.iter().filter(|(s, r)| s.chars().count() > 1 && rect.contains(r.center())) {
                assert!(r.left() >= rect.left() - 0.5 && r.right() <= rect.right() + 0.5, "{lang:?} {page:?}: `{s}` {r:?} が {rect:?} を超える");
            }
            let text = window(&ctx, &mut fx.app, COMPACT, &mut t);
            if lang == Lang::En {
                assert!(!text.chars().any(|c| ('\u{3040}'..='\u{9fff}').contains(&c)), "{page:?}: 日本語が残っている:\n{text}");
                assert!(!text.to_lowercase().contains("project"), "{text}");
            }
        }
    }
}

/// 上端の段がいちばん混む場合 (交戦中)。相手は国旗で並べ (3 国まで、残りは `+N`)、足りなければ仕事のボタンをアイコンと数だけにする。
#[test]
fn the_top_row_fits_on_the_phone_at_war_with_any_number_of_enemies() {
    for lang in [Lang::Ja, Lang::En] {
        let ctx = ui_ctx();
        let mut fx = fixture(if lang == Lang::En { "top_en" } else { "top_ja" }, lang);
        freeze(&mut fx);
        let me = fx.me;
        let metal = index(&fx, "metal");
        fx.app.start_project(metal, ProjectTarget::None);
        let others: Vec<RealmId> = fx.app.top_realms().into_iter().filter(|&r| r != me).collect();
        let mut t = 1.0;
        for n in 0..=others.len() {
            if n > 0 {
                fx.app.apply_sim(SimCommand::DeclareWar { a: me, b: others[n - 1] }).unwrap();
            }
            let all = texts(&ctx, &mut fx.app, COMPACT, &mut t);
            let row = ctx.memory(|m| m.area_rect(hud::tl_row2_id())).unwrap();
            let right = ctx.memory(|m| m.area_rect(hud::tr_row2_id())).unwrap();
            assert!(row.right() <= right.left(), "{lang:?} {n} 国: {row:?} {right:?}");
            assert!(hud::hud_cell_rect(&ctx, "tl_projects").is_some() && hud::hud_cell_rect(&ctx, "tl_log").is_some());
            assert_eq!(hud::hud_cell_rect(&ctx, "tl_enemy").is_some(), n > 0);
            let Some(cell) = hud::hud_cell_rect(&ctx, "tl_enemy") else { continue };
            let inside: Vec<&str> = all.iter().filter(|(_, r)| cell.contains(r.center())).map(|(s, _)| s.as_str()).collect();
            // 国旗の画像があるので名前は出ない。
            assert!(inside.is_empty(), "{lang:?} {n} 国: {inside:?}");
        }
        // 試作シナリオの相手は 3 国までなので、同じ国旗を足して 4 国以上を確かめる。
        let mut state = fx.app.top_bar_state();
        state.compact = true;
        let limit = ctx.memory(|m| m.area_rect(hud::tr_row2_id())).unwrap().left();
        for n in others.len() + 1..=12 {
            let player = state.player.as_mut().unwrap();
            let again = player.enemies[0].clone();
            player.enemies.push(again);
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, COMPACT)), ..Default::default() };
            t += 0.05;
            let mut out = ctx.run_ui(egui::RawInput { time: Some(t), ..input }, |ui| {
                hud::top_left_cluster(ui.ctx(), &state);
            });
            out.textures_delta.clear();
            let row = ctx.memory(|m| m.area_rect(hud::tl_row2_id())).unwrap();
            assert!(row.right() <= limit, "{lang:?} {n} 国: {row:?} {limit}");
            let cell = hud::hud_cell_rect(&ctx, "tl_enemy").unwrap();
            let mut found = Vec::new();
            for s in &out.shapes {
                if let egui::Shape::Text(x) = &s.shape {
                    if cell.contains(x.visual_bounding_rect().center()) {
                        found.push(x.galley.text().to_string());
                    }
                }
            }
            assert_eq!(found, [format!("+{}", n - 3)], "{lang:?} {n} 国");
        }
        // 広い画面では名前つきのまま。
        let all = texts(&ctx, &mut fx.app, DESKTOP, &mut t);
        let cell = hud::hud_cell_rect(&ctx, "tl_projects").unwrap();
        assert!(all.iter().any(|(s, r)| cell.contains(r.center()) && s.contains(if lang == Lang::En { "Construction" } else { "建設" })));
    }
}

/// 自国の名前が長いシナリオでも、右上の段に届かない (名前を省略する)。
#[test]
fn a_long_realm_name_is_shortened_on_the_phone() {
    let ctx = ui_ctx();
    let mut fx = fixture("longname", Lang::En);
    merge_loc(&fx._dir.join("loc/en.json"), &[("realm.ejp", "The United Federation of Eastern and Northern Japan")]);
    fx.app.reload_loc_table(false);
    let (me, other) = (fx.me, fx.other);
    fx.app.apply_sim(SimCommand::DeclareWar { a: me, b: other }).unwrap();
    let mut t = 1.0;
    let all = texts(&ctx, &mut fx.app, COMPACT, &mut t);
    let row = ctx.memory(|m| m.area_rect(hud::tl_row2_id())).unwrap();
    let right = ctx.memory(|m| m.area_rect(hud::tr_row2_id())).unwrap();
    assert!(row.right() <= right.left(), "{row:?} {right:?}");
    let cell = hud::hud_cell_rect(&ctx, "tl_name").unwrap();
    assert!(all.iter().any(|(s, r)| cell.contains(r.center()) && s.starts_with("The United") && s.ends_with('…')), "名前が残る");
    let all = texts(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert!(all.iter().any(|(s, _)| s.ends_with("Northern Japan")), "広い画面では省略しない");
}

/// グループが 1 つだけ (タブなし) でも、止まっていることが見出しで分かる。
#[test]
fn a_single_group_shows_paused_in_the_header() {
    let ctx = ui_ctx();
    let mut fx = fixture("one_group", Lang::Ja);
    let one = r#"{ "groups": [ { "id": "construction", "slots": 2 } ],
        "projects": [ { "id": "factory", "group": "construction", "target_type": "state", "work": 120 } ] }"#;
    std::fs::write(fx._dir.join("data/projects.json"), one).unwrap();
    fx.app.world = gsg_core::load_from_dir(&fx._dir.0).unwrap_or_else(|e| panic!("{e}"));
    let me = fx.me;
    fx.app.begin_match(Some(me));
    fx.app.guide.page = None;
    freeze(&mut fx);
    fx.app.start_project(0, ProjectTarget::State(fx.state));
    fx.app.project_nav.open(Page::List);
    let mut t = 1.0;
    assert!(has_line(&window(&ctx, &mut fx.app, COMPACT, &mut t), "1 / 2"));
    occupy(&mut fx.app, fx.capital, fx.other);
    let text = window(&ctx, &mut fx.app, COMPACT, &mut t);
    assert!(has_line(&text, "1 / 2  停止中"), "{text}");
}

/// 旗の画像が無い国は、色の旗だけでは分からないので名前を添える。それでも右上の段には届かない。
#[test]
fn enemies_without_a_flag_image_show_their_names_and_still_fit() {
    let ctx = ui_ctx();
    let mut fx = fixture("noflag", Lang::En);
    freeze(&mut fx);
    std::fs::remove_dir_all(fx._dir.join("gfx")).unwrap();
    let (me, other) = (fx.me, fx.other);
    let mut t = 1.0;
    fx.app.apply_sim(SimCommand::DeclareWar { a: me, b: other }).unwrap();
    let name = loc::realm_name(&fx.app.world, other).unwrap();
    let mut saw_name = false;
    let others: Vec<RealmId> = fx.app.top_realms().into_iter().filter(|&r| r != me && r != other).collect();
    for next in std::iter::once(None).chain(others.into_iter().map(Some)) {
        if let Some(b) = next {
            fx.app.apply_sim(SimCommand::DeclareWar { a: me, b }).unwrap();
        }
        let all = texts(&ctx, &mut fx.app, COMPACT, &mut t);
        let cell = hud::hud_cell_rect(&ctx, "tl_enemy").unwrap();
        saw_name |= all.iter().any(|(s, r)| cell.contains(r.center()) && name.starts_with(s.trim_end_matches('…')) && s.len() > 2);
        let row = ctx.memory(|m| m.area_rect(hud::tl_row2_id())).unwrap();
        let right = ctx.memory(|m| m.area_rect(hud::tr_row2_id())).unwrap();
        assert!(row.right() <= right.left(), "{row:?} {right:?}");
    }
    assert!(saw_name);
}

const SPEED_STATS: &str = r#"[
  { "id": "build_speed", "scope": "state", "side": "owner", "base": 2, "display": { "good": "up", "unit": "number", "decimals": 1 } },
  { "id": "hidden", "scope": "realm", "base": 1 },
  { "id": "industry", "scope": "realm", "base": 1, "display": { "good": "up", "unit": "number", "decimals": 1 } } ]"#;
const SPEED_MOD: &str = r#"{ "id": "always", "when": "realm.war_count >= 0", "effects": [ { "target": "stat.build_speed", "add": 1 } ] }"#;

#[test]
fn daily_progress_opens_the_breakdown_of_what_makes_it_faster() {
    for size in [DESKTOP, COMPACT] {
        let ctx = ui_ctx();
        let mut fx = fixture(if size == COMPACT { "speed_c" } else { "speed" }, Lang::Ja);
        let path = fx._dir.join("data/modifiers.json");
        let mut mods: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        mods["stats"] = serde_json::from_str(SPEED_STATS).unwrap();
        mods["modifiers"].as_array_mut().unwrap().push(serde_json::from_str(SPEED_MOD).unwrap());
        std::fs::write(&path, mods.to_string()).unwrap();
        let text = PROJECTS.replace("\"speed\": 2", "\"speed\": \"state.stat.build_speed\"").replace(
            "\"id\": \"fort\", \"group\": \"construction\", \"target_type\": \"province\", \"work\": 3",
            "\"id\": \"fort\", \"group\": \"construction\", \"target_type\": \"province\", \"work\": 3, \"speed\": \"realm.stat.industry * province.state.stat.build_speed\"",
        );
        // 画面に出さない数値 (`display` なし) だけを読む。
        let text = text.replace("\"id\": \"metal\", \"group\": \"research\"", "\"id\": \"metal\", \"group\": \"research\", \"speed\": \"realm.stat.hidden\"");
        assert!(text.contains("realm.stat.hidden") && text.contains("realm.stat.industry"));
        std::fs::write(fx._dir.join("data/projects.json"), text).unwrap();
        fx.app.world = gsg_core::load_from_dir(&fx._dir.0).unwrap_or_else(|e| panic!("{e}"));
        let me = fx.me;
        fx.app.begin_match(Some(me));
        fx.app.guide.page = None;
        fx.app.selected = ProvinceId(0);
        merge_loc(&fx._dir.join("loc/ja.json"), &[("stat.build_speed", "建設の速さ"), ("stat.industry", "工業力"), ("modifier.always", "勤勉")]);
        fx.app.reload_loc_table(false);
        let mut t = 1.0;

        // 数値が 1 つなら、押すとその内訳が開く。
        let factory = Page::Detail { project: index(&fx, "factory"), target: ProjectTarget::State(fx.state) };
        fx.app.project_nav.open(factory);
        tap_window(&ctx, &mut fx.app, size, "1日の進み", &mut t);
        let card = area_texts(&ctx, &mut fx.app, size, crate::ui::inspect::card_id(), &mut t);
        assert!(card.contains("建設の速さ") && card.contains("勤勉"), "{card}");
        fx.app.inspect.close();
        assert_eq!(fx.app.project_nav.page(), Some(factory), "内訳を閉じると詳細に戻る");

        // 2 つ以上なら一覧を挟む。
        fx.app.project_nav.open(Page::Detail { project: index(&fx, "fort"), target: ProjectTarget::Province(fx.capital) });
        tap_window(&ctx, &mut fx.app, size, "1日の進み", &mut t);
        let card = area_texts(&ctx, &mut fx.app, size, crate::ui::inspect::card_id(), &mut t);
        assert!(card.contains("工業力") && card.contains("建設の速さ") && card.contains("1日の進み"), "{card}");
        tap_in(&ctx, &mut fx.app, size, crate::ui::inspect::card_id(), "工業力", &mut t);
        assert_eq!(fx.app.inspect.depth(), 2);
        fx.app.inspect.close();

        // 画面に出す数値を読まないものは押せない。
        fx.app.project_nav.open(Page::Detail { project: index(&fx, "metal"), target: ProjectTarget::None });
        tap_window(&ctx, &mut fx.app, size, "1日の進み", &mut t);
        assert!(!fx.app.inspect.is_open());
    }
}

#[test]
fn lists_opened_from_a_place_show_only_what_can_start_now() {
    let mut fx = fixture("only_startable", Lang::Ja);
    freeze(&mut fx);
    let place = Place::Province(fx.capital);
    let (factory, fort) = (index(&fx, "factory"), index(&fx, "fort"));
    assert_eq!(projects::startable_at(&fx.app.world, fx.me, place).len(), 2);
    // 枠が埋まると、始められるものは無くなり、進行中だけになる。
    fx.app.start_project(factory, ProjectTarget::State(fx.state));
    assert!(projects::startable_at(&fx.app.world, fx.me, place).is_empty());
    assert_eq!(projects::province_counts(&fx.app.world, Some(fx.me), fx.capital), Some((1, 0)));
    // ほかの県では、何も無いので行を出さない。
    let elsewhere = fx.app.world.provinces.iter().find(|p| p.controller == Some(fx.me) && p.state_id != Some(fx.state)).unwrap().id;
    assert_eq!(projects::province_counts(&fx.app.world, Some(fx.me), elsewhere), None);
    // 占領された県は対象にできない。
    fx.app.cancel_project(factory, ProjectTarget::State(fx.state));
    occupy(&mut fx.app, fx.capital, fx.other);
    assert!(!projects::startable_at(&fx.app.world, fx.me, place).iter().any(|&(k, _)| k == factory || k == fort));
}

#[test]
fn every_reason_the_core_can_give_is_translated() {
    let mut fx = fixture("reasons", Lang::En);
    loc::set_active(Lang::En, &Arc::default());
    let (factory, steel) = (index(&fx, "factory"), index(&fx, "steel"));
    let target = ProjectTarget::State(fx.state);
    fx.app.start_project(factory, target);
    let world = &fx.app.world;
    let checks = [
        world.project_check(fx.me, factory, target),
        world.project_check(fx.me, steel, ProjectTarget::None),
        world.project_check(fx.me, factory, ProjectTarget::State(StateId(0))),
    ];
    // 残りはコアの文言をそのまま並べる (`projects/run.rs` の `project_check`)。
    let rest = [
        "陣営がありません",
        "宗主のいる陣営は始められません",
        "決着がついています",
        "脱落しています",
        "同じ対象で進めています",
        "枠が空いていません",
        "完了済みです (1 回だけ)",
        "別の対象で進めています (1 回だけ)",
        "条件を満たしていません (表示されない)",
        "条件を満たしていません",
        "自分の国は対象にできません",
        "独立していないか、脱落した国は対象にできません",
        "自国の領土ではありません",
        "占領されています",
    ];
    for reason in checks.into_iter().map(|c| c.unwrap_err()).chain(rest.map(String::from)) {
        let text = ui::errors::project_block_text(world, fx.me, &[], &reason);
        assert!(!text.chars().any(|c| ('\u{3040}'..='\u{9fff}').contains(&c)), "{reason} -> {text}");
    }
}
