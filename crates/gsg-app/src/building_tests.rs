//! M7d-2 Step 4: 施設の画面のテスト。
//!
//! 同梱シナリオには定義が無いので、試作シナリオを一時フォルダへ写して `buildings.json` などを足す
//! (`assets/` は書き換えない)。
use std::path::Path;

use eframe::egui::{self, Pos2, Rect};
use gsg_core::{ModifierPlace, ModifierSource, ProjectTarget, ProvinceId, RealmId, SimCommand, StateId};

use super::landmark_tests::{copy_dir, frame_sized, tap, COMPACT, DESKTOP};
use super::*;
use crate::session::Phase;
use crate::tests::TestTempDir;
use crate::ui::breakdown::{self, BreakdownState, BreakdownTarget};
use crate::ui::buildings::{self, SlotsView};
use crate::ui::inspect::{self, InspectPage, Line};
use crate::ui::loc::{self, Lang};
use crate::ui::projects::{self, Page, Place};
use crate::ui::{self, hud, theme, UiMode};

const BUILDINGS: &str = r#"{
  "slot_groups": [ { "id": "industry", "scope": "state", "slots": "state.industry_slots" } ],
  "buildings": [
    { "id": "civil_factory", "scope": "state", "slot_group": "industry", "icon": "factory",
      "name": "custom.civil",
      "effects": [ { "target": "resource_income", "add": 2 } ] },
    { "id": "arms_factory", "scope": "state", "slot_group": "industry", "icon": "arms",
      "effects": [ { "target": "resource_income", "add": 1 } ] },
    { "id": "fort", "scope": "province", "max_level": 3, "icon": "fort",
      "effects": [ { "target": "unit_defense", "mult": 0.1 } ] },
    { "id": "port", "scope": "province", "max_level": 1, "icon": "port" },
    { "id": "rail", "scope": "province", "max_level": 2, "icon": "train" }
  ],
  "initial": [ { "state": STATE, "levels": { "civil_factory": 3, "arms_factory": 1 } },
               { "province": CAPITAL, "levels": { "fort": 2, "port": 1, "rail": 1 } } ]
}"#;

const PROJECTS: &str = r#"{
  "groups": [ { "id": "construction", "slots": 6 } ],
  "projects": [
    { "id": "build_arms", "group": "construction", "target_type": "state", "work": 120, "builds": "arms_factory" },
    { "id": "convert", "group": "construction", "target_type": "state", "work": 60,
      "removes": "civil_factory", "builds": "arms_factory" },
    { "id": "build_fort", "group": "construction", "target_type": "province", "work": 30, "builds": "fort" },
    { "id": "build_rail", "group": "construction", "target_type": "province", "work": 30, "builds": "rail" },
    { "id": "demolish_port", "group": "construction", "target_type": "province", "work": 30, "removes": "port" },
    { "id": "shrink", "group": "construction", "target_type": "state", "work": 1,
      "on_complete": [ { "effect": "set_variable", "variable": "state.industry_slots", "value": "2" } ] }
  ]
}"#;

const NAMES_JA: &[(&str, &str)] = &[
    ("custom.civil", "民需工場"),
    ("building.civil_factory.desc", "毎日の物資を増やします。"),
    ("building.arms_factory", "軍需工場"),
    ("building.fort", "要塞"),
    ("building.port", "港"),
    ("building.rail", "鉄道"),
    ("building_group.industry", "工業"),
    ("project_group.construction", "建設"),
    ("project.build_arms", "軍需工場の建設"),
    ("project.convert", "軍需への転換"),
    ("project.build_fort", "要塞の建設"),
    ("project.build_rail", "鉄道の敷設"),
    ("project.demolish_port", "港の取り壊し"),
    ("project.shrink", "縮小"),
];

const NAMES_EN: &[(&str, &str)] = &[
    ("custom.civil", "Civilian factory"),
    ("building.civil_factory.desc", "Adds daily supplies."),
    ("building.arms_factory", "Arms factory"),
    ("building.fort", "Fort"),
    ("building.port", "Port"),
    ("building.rail", "Railway"),
    ("building_group.industry", "Industry"),
    ("project_group.construction", "Construction"),
    ("project.build_arms", "Build arms factory"),
    ("project.convert", "Convert to arms"),
    ("project.build_fort", "Build fort"),
    ("project.build_rail", "Lay railway"),
    ("project.demolish_port", "Demolish port"),
    ("project.shrink", "Downsize"),
];

struct Fx {
    app: GsgApp,
    dir: TestTempDir,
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

/// `buildings` は `STATE` と `CAPITAL` を首都のステートと県に置き換えて書く。`modifiers` が偽なら `modifiers.json` を消す。
fn fixture_with(name: &str, lang: Lang, buildings_json: &str, modifiers: bool) -> Fx {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype");
    let dir = TestTempDir::new(&format!("gsg_buildings_{name}"));
    for sub in ["data", "map", "loc", "gfx"] {
        copy_dir(&src.join(sub), &dir.join(sub));
    }
    let base = gsg_core::load_from_dir(&src).unwrap();
    let ejp = base.realms.iter().find(|r| r.tag == "EJP").unwrap().id;
    let home = base.provinces.iter().find(|p| p.controller == Some(ejp) && base.province_has_tag(p.id, "capital")).unwrap();
    let (capital, state) = (home.id, home.state_id.unwrap());
    let text = buildings_json.replace("STATE", &state.0.to_string()).replace("CAPITAL", &capital.0.to_string());
    std::fs::write(dir.join("data/buildings.json"), text).unwrap();
    std::fs::write(dir.join("data/projects.json"), PROJECTS).unwrap();
    std::fs::write(
        dir.join("data/variables.json"),
        r#"{ "variables": [
            { "name": "realm.war_weariness", "type": "fixed", "default": 0, "min": 0, "max": 100 },
            { "name": "state.industry_slots", "type": "fixed", "min": 0, "default": 6 }
        ] }"#,
    )
    .unwrap();
    if !modifiers {
        // 出来事は修正値を参照するので、一緒に外す。
        std::fs::remove_file(dir.join("data/modifiers.json")).unwrap();
        std::fs::remove_file(dir.join("data/events.json")).unwrap();
    }
    merge_loc(&dir.join("loc/ja.json"), NAMES_JA);
    merge_loc(&dir.join("loc/en.json"), NAMES_EN);

    let mut app = crate::tests::make_test_app();
    app.world = gsg_core::load_from_dir(&dir).unwrap_or_else(|e| panic!("{e}"));
    app.assets_dir = Some(dir.0.clone());
    app.phase = Phase::NationSelect;
    app.saves_dir = std::env::temp_dir().join(format!("gsg_buildings_saves_{name}_{}", std::process::id()));
    app.lang = lang;
    app.lang_override = Some(lang);
    app.reload_loc_table(false);
    let me = app.world.realms.iter().find(|r| r.tag == "EJP").unwrap().id;
    let other = app.world.realms.iter().find(|r| r.tag == "CJP").unwrap().id;
    app.begin_match(Some(me));
    app.guide.page = None;
    app.selected = ProvinceId(0);
    app.selection.clear();
    let ids: Vec<RealmId> = app.world.realms.iter().filter(|r| r.id.0 != 0).map(|r| r.id).collect();
    for r in ids {
        let _ = app.apply_sim(SimCommand::SetRealmAi { realm: r, enabled: false });
    }
    Fx { app, dir, me, other, capital, state }
}

fn fixture(name: &str, lang: Lang) -> Fx {
    fixture_with(name, lang, BUILDINGS, true)
}

fn ui_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    ctx
}

fn texts(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, t: &mut f64) -> Vec<(String, Rect)> {
    let mut out = Vec::new();
    for _ in 0..4 {
        *t += 0.05;
        out = frame_sized(ctx, app, size, vec![], *t);
    }
    out
}

fn area_texts(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, id: egui::Id, t: &mut f64) -> Vec<String> {
    let all = texts(ctx, app, size, t);
    let rect = ctx.memory(|m| m.area_rect(id)).expect("領域がある");
    all.into_iter().filter(|(_, r)| rect.contains(r.center())).map(|(s, _)| s).collect()
}

fn has(lines: &[String], line: &str) -> bool {
    lines.iter().any(|l| l == line)
}

fn tap_in(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, id: egui::Id, needle: &str, t: &mut f64) {
    let all = texts(ctx, app, size, t);
    let rect = ctx.memory(|m| m.area_rect(id)).expect("領域がある");
    let hit = all
        .iter()
        .find(|(s, r)| s == needle && rect.contains(r.center()))
        .unwrap_or_else(|| panic!("`{needle}` がない: {:?}", all.iter().map(|(s, _)| s).collect::<Vec<_>>()));
    tap(ctx, app, size, hit.1.center(), t);
}

fn run_days(app: &mut GsgApp, days: u64) {
    for _ in 0..days * 24 {
        app.world.step();
    }
}

fn index(fx: &Fx, id: &str) -> usize {
    fx.app.world.projects().index(id).unwrap()
}

fn building(fx: &Fx, id: &str) -> usize {
    fx.app.world.buildings().index(id).unwrap()
}

fn page_lines(fx: &Fx, province: ProvinceId) -> Vec<String> {
    let view = inspect::build(&fx.app.world, &InspectPage::Buildings { province, player: Some(fx.me) }, UiMode::Player);
    view.body
        .iter()
        .chain(&view.foot)
        .map(|line| match line {
            Line::Section(s) => format!("# {s}"),
            Line::Text { text, .. } => text.clone(),
            Line::Slots(s) => format!("{} {} {}", s.name, s.count(), s.plus().unwrap_or_default()).trim_end().to_string(),
            Line::Building(b) => format!(
                "{} {} [{}] [{}]",
                b.name,
                b.value,
                b.effects.clone().unwrap_or_default(),
                b.status.clone().unwrap_or_default()
            ),
            Line::Jobs { label, value, .. } => format!("{label} {value}"),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn scenarios_without_buildings_show_nothing_new() {
    let mut app = crate::tests::make_test_app();
    app.world = gsg_core::load_from_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype")).unwrap();
    assert!(app.world.provinces.iter().all(|p| buildings::panel_row(&app.world, p.id).is_none()));
    assert!(ui::has_breakdowns(&app.world) == app.world.modifiers().is_present());
}

#[test]
fn icon_names_map_to_pictograms_and_unknown_ones_stay_text() {
    for name in ["factory", "arms", "fort", "port"] {
        assert!(buildings::picto(Some(name)).is_some(), "{name}");
    }
    assert!(buildings::picto(Some("train")).is_none() && buildings::picto(None).is_none());
}

#[test]
fn the_panel_row_lists_levels_and_appears_only_with_something_to_show() {
    let fx = fixture("row", Lang::Ja);
    let row = buildings::panel_row(&fx.app.world, fx.capital).unwrap();
    let got: Vec<(&str, u32, bool)> = row.items.iter().map(|(i, n, l)| (n.as_str(), *l, i.is_some())).collect();
    // この県、ステートの順。アイコンを知らない鉄道は文字だけ。
    assert_eq!(
        got,
        [("要塞", 2, true), ("港", 1, true), ("鉄道", 1, false), ("民需工場", 3, true), ("軍需工場", 1, true)]
    );
    // レベルの無い県でも、ステートに枠があれば行が出る (レベル 0 は並べない)。
    let other = fx.app.world.provinces.iter().find(|p| p.state_id != Some(fx.state) && p.controller == Some(fx.me)).unwrap().id;
    let row = buildings::panel_row(&fx.app.world, other).unwrap();
    assert!(row.items.is_empty() && row.free == 6, "{row:?}");

    // 枠もレベルも無ければ行は無い。建設中だけでも行は出る。
    let empty = r#"{ "slot_groups": [ { "id": "industry", "scope": "state", "slots": 0 } ],
        "buildings": [
          { "id": "civil_factory", "scope": "state", "slot_group": "industry" },
          { "id": "arms_factory", "scope": "state", "slot_group": "industry" },
          { "id": "fort", "scope": "province", "max_level": 3 },
          { "id": "port", "scope": "province", "max_level": 1 },
          { "id": "rail", "scope": "province", "max_level": 2 } ] }"#;
    let mut fx = fixture_with("row_empty", Lang::Ja, empty, true);
    assert_eq!(buildings::panel_row(&fx.app.world, fx.capital), None);
    let fort = index(&fx, "build_fort");
    fx.app.start_project(fort, ProjectTarget::Province(fx.capital));
    let row = buildings::panel_row(&fx.app.world, fx.capital).unwrap();
    assert!(row.items.is_empty() && row.constructing == 1, "{row:?}");
}

#[test]
fn a_narrow_row_counts_the_rest_as_plus_n() {
    let ctx = ui_ctx();
    // 先頭の要塞にアイコンが無く、名前が長い。
    let text = BUILDINGS.replace("\"max_level\": 3, \"icon\": \"fort\"", "\"max_level\": 3");
    let mut fx = fixture_with("plus", Lang::En, &text, true);
    merge_loc(&fx.dir.join("loc/en.json"), &[("building.fort", "Transcontinental fortification line")]);
    fx.app.reload_loc_table(false);
    fx.app.selected = fx.capital;
    let mut t = 1.0;
    let panel = area_texts(&ctx, &mut fx.app, COMPACT, hud::province_panel_id(), &mut t);
    assert!(panel.iter().any(|s| s.len() > 1 && s.starts_with('+') && s[1..].parse::<u32>().is_ok()), "{panel:?}");
    // 省略しても galley の文字は元のままなので、描いた幅で確かめる。
    let all = texts(&ctx, &mut fx.app, COMPACT, &mut t);
    let (_, r) = all.iter().find(|(s, _)| s.starts_with("Transcontinental")).expect("先頭の施設は出る");
    assert!(r.width() <= 16.0 * theme::U + 0.5, "アイコンの無い長い名前は省略する: {r:?}");
}

#[test]
fn with_every_row_on_the_phone_the_header_and_actions_stay_visible() {
    for lang in [Lang::Ja, Lang::En] {
        let ctx = ui_ctx();
        let mut fx = fixture(if lang == Lang::En { "tall_en" } else { "tall_ja" }, lang);
        // 要所・勝利点・数値・仕事・施設の行がそろう県。
        let path = fx.dir.join("data/modifiers.json");
        let mut mods: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        mods["stats"] = serde_json::json!([ { "id": "infra", "scope": "state", "side": "owner", "base": 3,
            "display": { "good": "up", "unit": "number" } } ]);
        std::fs::write(&path, mods.to_string()).unwrap();
        fx.app.world = gsg_core::load_from_dir(&fx.dir.0).unwrap_or_else(|e| panic!("{e}"));
        let me = fx.me;
        fx.app.begin_match(Some(me));
        fx.app.guide.page = None;
        let screen = Rect::from_min_size(Pos2::ZERO, COMPACT);
        // 行の少ない県 (他国) から切り替えた最初のフレームでも、行動の段は見える (下の段が 2 行に増えるときだけ、
        // 1 フレームの間、増えた分がはみ出す)。
        let quiet = fx.app.world.provinces.iter().find(|p| p.controller == Some(fx.other)).unwrap().id;
        fx.app.selected = quiet;
        let mut t = 1.0;
        texts(&ctx, &mut fx.app, COMPACT, &mut t);
        fx.app.selected = fx.capital;
        t += 0.05;
        frame_sized(&ctx, &mut fx.app, COMPACT, vec![], t);
        let first = ctx.memory(|m| m.area_rect(hud::province_panel_id())).unwrap();
        assert!(first.bottom() <= COMPACT.y + theme::SPACE_SM, "{lang:?}: 最初のフレーム {first:?}");
        let all = texts(&ctx, &mut fx.app, COMPACT, &mut t);
        let rect = ctx.memory(|m| m.area_rect(hud::province_panel_id())).unwrap();
        assert!(screen.contains_rect(rect), "{lang:?}: {rect:?}");
        assert!(rect.top() >= theme::LEFT_TOP - 0.5, "{lang:?}: 上の段に重なる {rect:?}");
        // 行動の段 (この場面では編成の行か、編成できない理由) はパネルの中に丸ごと見える。
        let recruit = if lang == Lang::En { "Recruit" } else { "部隊編成" };
        let found = all.iter().find(|(s, r)| s.starts_with(recruit) && rect.contains(r.center()));
        let (_, r) = found.unwrap_or_else(|| panic!("{lang:?}: 行動の段が見えない {rect:?}"));
        assert!(r.bottom() <= rect.bottom() && rect.bottom() <= COMPACT.y, "{r:?}");
        let title = ui::province_display(&fx.app.world, fx.capital, UiMode::Player);
        assert!(all.iter().any(|(s, r)| *s == title && rect.contains(r.center())), "見出しが見える");
    }
}

#[test]
fn the_row_opens_the_list_with_headings_and_leads_to_the_jobs() {
    for size in [DESKTOP, COMPACT] {
        let ctx = ui_ctx();
        let mut fx = fixture(if size == COMPACT { "list_c" } else { "list" }, Lang::Ja);
        fx.app.selected = fx.capital;
        let mut t = 1.0;
        tap_in(&ctx, &mut fx.app, size, hud::province_panel_id(), "施設", &mut t);
        assert_eq!(fx.app.inspect.current(), Some(&InspectPage::Buildings { province: fx.capital, player: Some(fx.me) }));
        let card = area_texts(&ctx, &mut fx.app, size, inspect::card_id(), &mut t);
        for line in ["施設", "この県", "要塞", "Lv 2/3", "鉄道"] {
            assert!(has(&card, line), "{line}: {card:?}");
        }
        assert!(has(&card, "建設"), "始められるものへの入口: {card:?}");
        // 要塞を押すと説明、戻れる。
        tap_in(&ctx, &mut fx.app, size, inspect::card_id(), "要塞", &mut t);
        assert_eq!(fx.app.inspect.depth(), 2);
        let card = area_texts(&ctx, &mut fx.app, size, inspect::card_id(), &mut t);
        assert!(has(&card, "レベル") && has(&card, "2/3") && has(&card, "+20%"), "{card:?}");
        fx.app.inspect.back();
        tap_in(&ctx, &mut fx.app, size, inspect::card_id(), "建設", &mut t);
        assert_eq!(fx.app.project_nav.page(), Some(Page::Place(Place::Province(fx.capital))));
        assert!(!fx.app.inspect.is_open());
    }
}

#[test]
fn headings_slots_status_and_occupation_lines() {
    let mut fx = fixture("status", Lang::Ja);
    let (arms, convert) = (index(&fx, "build_arms"), index(&fx, "convert"));
    let here = ProjectTarget::State(fx.state);
    fx.app.start_project(arms, here);
    fx.app.start_project(convert, here);
    let state_name = loc::state_name_of(fx.app.world.state(fx.state).unwrap());
    let lines = page_lines(&fx, fx.capital);
    assert_eq!(lines[0], "# この県");
    assert!(lines.contains(&format!("# {state_name}")), "{lines:?}");
    // 建っている 4、建設中 1 (同じ枠の中の転換は新しい枠を取らない)。
    assert!(lines.contains(&"工業 4/6 +1".to_string()), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("民需工場 Lv 3 ") && l.contains("軍需工場へ転換中 −1")), "{lines:?}");
    assert!(
        lines.iter().any(|l| l.starts_with("軍需工場 Lv 1 ") && l.contains("建設中 +1") && l.contains("民需工場から転換中 +1")),
        "{lines:?}"
    );
    assert!(!lines.iter().any(|l| l.contains("占領中")));

    // 一部占領: ステートの欄に使っている国、県の欄には無い。
    let other_province =
        fx.app.world.state(fx.state).unwrap().provinces.iter().copied().find(|&p| p != fx.capital).unwrap();
    fx.app.apply_sim(SimCommand::SetController { province: other_province, realm: fx.other }).unwrap();
    let lines = page_lines(&fx, fx.capital);
    let them = ui::realm_display(&fx.app.world, fx.other, UiMode::Player);
    let us = ui::realm_display(&fx.app.world, fx.me, UiMode::Player);
    let occupied: Vec<&String> = lines.iter().filter(|l| l.starts_with("占領中: ")).collect();
    assert_eq!(occupied.len(), 1, "{lines:?}");
    assert!(occupied[0].contains(&format!("{them} 1/")) && !occupied[0].contains(&us));
}

/// 枠の四角の数を塗り色ごとに数える。
fn squares(view: &SlotsView) -> (usize, usize, usize) {
    let ctx = ui_ctx();
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, DESKTOP)), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        ui.set_width(300.0);
        buildings::paint_slots(ui, view);
    });
    out.textures_delta.clear();
    let mut n = (0, 0, 0);
    for s in &out.shapes {
        if let egui::Shape::Rect(r) = &s.shape {
            if (r.rect.width() - theme::SWATCH).abs() < 0.1 {
                if r.fill == theme::HEADER_BG {
                    n.0 += 1;
                } else if r.fill == theme::SLOT_PENDING {
                    n.1 += 1;
                } else if r.fill == theme::SURFACE_BG {
                    n.2 += 1;
                }
            }
        }
    }
    n
}

#[test]
fn slot_squares_count_built_constructing_and_free_and_switch_to_a_bar() {
    let view = |built, constructing, slots| SlotsView { name: "工業".into(), built, constructing, slots: Some(slots) };
    let v = view(4, 1, 6);
    assert_eq!((v.count().as_str(), v.plus().as_deref(), v.cells(), v.over()), ("4/6", Some("+1"), 6, false));
    assert_eq!(squares(&v), (4, 1, 1));
    assert_eq!(squares(&view(10, 0, 10)), (10, 0, 0));
    // 10 を超えたら四角を並べず、数と横棒にする。
    assert_eq!(squares(&view(8, 2, 11)), (0, 0, 0));
    // 枠が減って使用数が超えた。
    let over = view(4, 1, 2);
    assert!(over.over() && over.cells() == 5);
    assert_eq!(squares(&over), (4, 1, 0));
}

#[test]
fn slots_lowered_below_the_use_stay_shown_as_over() {
    let mut fx = fixture("over", Lang::Ja);
    let shrink = index(&fx, "shrink");
    fx.app.start_project(shrink, ProjectTarget::State(fx.state));
    run_days(&mut fx.app, 2);
    let lines = page_lines(&fx, fx.capital);
    assert!(lines.contains(&"工業 4/2".to_string()), "{lines:?}");
}

#[test]
fn slots_that_cannot_be_evaluated_show_a_question_mark() {
    let v = SlotsView { name: "工業".into(), built: 0, constructing: 0, slots: None };
    assert_eq!((v.count().as_str(), v.plus(), v.cells(), v.over()), ("?", None, 0, false));
    let text = BUILDINGS.replace("\"slots\": \"state.industry_slots\"", "\"slots\": \"6 / (state.industry_slots - 2)\"");
    assert_ne!(text, BUILDINGS);
    let mut fx = fixture_with("bad_slots", Lang::Ja, &text.replace("\"civil_factory\": 3, \"arms_factory\": 1", "\"civil_factory\": 1"), true);
    // 枠の式の分母が 0 になる。
    let shrink = index(&fx, "shrink");
    fx.app.start_project(shrink, ProjectTarget::State(fx.state));
    run_days(&mut fx.app, 2);
    let lines = page_lines(&fx, fx.capital);
    assert!(lines.contains(&"工業 ?".to_string()), "{lines:?}");
    // ステートの枠が分からず、何も無い県では、行を出さない (「空き 0」と言わない)。
    let row = buildings::panel_row(&fx.app.world, fx.capital).unwrap();
    assert_eq!(row.free, 0);
    assert!(!row.items.is_empty());
}

#[test]
fn pages_of_vanished_buildings_close_after_a_reload() {
    let ctx = ui_ctx();
    let mut fx = fixture("reload", Lang::Ja);
    fx.app.selected = fx.capital;
    let place = gsg_core::ModifierPlace::Province(fx.capital);
    fx.app.inspect.pin(InspectPage::Buildings { province: fx.capital, player: Some(fx.me) });
    fx.app.inspect.push(InspectPage::Building { province: fx.capital, place, building: building(&fx, "fort") });
    let mut t = 1.0;
    texts(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert_eq!(fx.app.inspect.depth(), 2);
    // 施設の並びが変わり、同じ番号がステートの施設になった。
    let world = std::mem::replace(
        &mut fx.app.world,
        gsg_core::load_from_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype")).unwrap(),
    );
    texts(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert!(!fx.app.inspect.is_open(), "施設の定義が無くなった");
    let civil = world.buildings().index("civil_factory").unwrap();
    assert!(!buildings::page_is_current(&world, fx.capital, Some((place, civil))));
    assert!(!buildings::page_is_current(&world, fx.capital, Some((place, 99))));
    assert!(!buildings::page_is_current(&world, ProvinceId(0), None));
}

#[test]
fn project_details_show_what_is_added_and_removed_on_completion() {
    let ctx = ui_ctx();
    let mut fx = fixture("completion", Lang::Ja);
    let mut t = 1.0;
    let convert = index(&fx, "convert");
    fx.app.project_nav.open(Page::Detail { project: convert, target: ProjectTarget::State(fx.state) });
    let lines = area_texts(&ctx, &mut fx.app, DESKTOP, projects::popup_id(), &mut t);
    // 見出しの下に、減る施設 (−1)、増える施設 (+1) の順。行の中は右端の値を先に描く。
    let at = |s: &str| lines.iter().position(|l| l == s).unwrap_or_else(|| panic!("{s}: {lines:?}"));
    assert_eq!(lines[at("完了時") + 1..at("完了時") + 5], ["−1", "民需工場", "+1", "軍需工場"]);

    // 取り除く施設が無い場所では一覧に出ない。
    let demolish = index(&fx, "demolish_port");
    let place = Place::Province(fx.capital);
    assert!(projects::startable_at(&fx.app.world, fx.me, place).iter().any(|&(k, _)| k == demolish));
    let elsewhere = fx.app.world.provinces.iter().find(|p| p.id != fx.capital && p.controller == Some(fx.me)).unwrap().id;
    assert!(!projects::startable_at(&fx.app.world, fx.me, Place::Province(elsewhere)).iter().any(|&(k, _)| k == demolish));
}

#[test]
fn building_reasons_are_translated_with_names() {
    let mut fx = fixture("reasons", Lang::En);
    let cost: [gsg_core::Fixed; 0] = [];
    for reason in [
        "取り除く施設 `port` がありません",
        "施設 `port` は最大レベルです (建設中を含む)",
        "施設の枠 `industry` が空いていません",
    ] {
        let text = ui::errors::project_block_text(&fx.app.world, fx.me, &cost, reason);
        assert!(!text.chars().any(|c| ('\u{3040}'..='\u{9fff}').contains(&c)), "{reason} -> {text}");
        assert!(text.contains("Port") || text.contains("Industry"), "{text}");
    }
    // Core が実際に返す理由。
    let fort = index(&fx, "build_rail");
    let target = ProjectTarget::Province(fx.capital);
    fx.app.start_project(fort, target);
    let demolish = index(&fx, "demolish_port");
    fx.app.start_project(demolish, target);
    let elsewhere = fx.app.world.provinces.iter().find(|p| p.id != fx.capital && p.controller == Some(fx.me)).unwrap().id;
    let reason = fx.app.world.project_check(fx.me, demolish, ProjectTarget::Province(elsewhere)).unwrap_err();
    let text = ui::errors::project_block_text(&fx.app.world, fx.me, &cost, &reason);
    assert_eq!(text, "No Port to remove", "{reason}");
}

#[test]
fn breakdown_descriptions_use_the_building_key_even_with_a_renamed_building() {
    let fx = fixture("desc", Lang::Ja);
    let target = BreakdownTarget::income(fx.me, gsg_core::ResourceId::MAIN);
    let state = BreakdownState::new(target);
    let source = ModifierSource::Building { level: 3 };
    let view = breakdown::source_view(&fx.app.world, state, "building.civil_factory", &source, UiMode::Player);
    assert!(
        view.body.iter().any(|l| matches!(l, Line::Text { text, .. } if text == "毎日の物資を増やします。")),
        "{:?}",
        view.body
    );
}

#[test]
fn breakdowns_open_with_buildings_only() {
    let ctx = ui_ctx();
    let mut fx = fixture_with("no_modifiers", Lang::Ja, BUILDINGS, false);
    assert!(!fx.app.world.modifiers().is_present() && ui::has_breakdowns(&fx.app.world));
    assert!(fx.app.player_bar().unwrap().resource.unwrap().breakdown);
    fx.app.selected = fx.capital;
    let mut t = 1.0;
    tap_in(&ctx, &mut fx.app, DESKTOP, hud::province_panel_id(), "日収", &mut t);
    assert!(fx.app.inspect.is_open());
}

#[test]
fn every_screen_fits_on_the_phone_in_both_languages() {
    for lang in [Lang::Ja, Lang::En] {
        let ctx = ui_ctx();
        let mut fx = fixture(if lang == Lang::En { "fit_en" } else { "fit_ja" }, lang);
        let (arms, convert) = (index(&fx, "build_arms"), index(&fx, "convert"));
        let here = ProjectTarget::State(fx.state);
        fx.app.start_project(arms, here);
        fx.app.start_project(convert, here);
        fx.app.selected = fx.capital;
        let mut t = 1.0;
        let fort = building(&fx, "fort");
        let screen = Rect::from_min_size(Pos2::ZERO, COMPACT);
        let list = InspectPage::Buildings { province: fx.capital, player: Some(fx.me) };
        let detail =
            InspectPage::Building { province: fx.capital, place: ModifierPlace::Province(fx.capital), building: fort };
        for page in [list, detail] {
            fx.app.inspect.pin(page);
            let lines = area_texts(&ctx, &mut fx.app, COMPACT, inspect::card_id(), &mut t);
            let rect = ctx.memory(|m| m.area_rect(inspect::card_id())).unwrap();
            assert!(screen.contains_rect(rect), "{lang:?}: {rect:?}");
            if lang == Lang::En {
                assert!(!lines.iter().any(|l| l.chars().any(|c| ('\u{3040}'..='\u{9fff}').contains(&c))), "{lines:?}");
            }
        }
        fx.app.inspect.close();
        fx.app.project_nav.open(Page::Detail { project: convert, target: here });
        let lines = area_texts(&ctx, &mut fx.app, COMPACT, projects::popup_id(), &mut t);
        assert!(has(&lines, if lang == Lang::En { "On completion" } else { "完了時" }), "{lines:?}");
        assert!(screen.contains_rect(ctx.memory(|m| m.area_rect(projects::popup_id())).unwrap()));
    }
}
