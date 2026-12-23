//! M7d-2 (施設: 枠・最大レベル・転換・効果・占領と講和・効果 `change_building`・セーブ・ロードの誤り) の単体テスト。
//! `units_tests.rs` の帯状マップを使う。
//!
//! ```text
//! P1 P2 P3 | P4 P5 P6 | P7 | P8   (AAA=S1 | BBB=S2 | CCC=S3 | DDD=S4)、P9 は海、P10 は通れない (S2)
//! ```

use super::*;
use crate::cession::PeaceTerms;
use crate::command::SimCommand;
use crate::console_parser::{parse_console_line, ConsoleAction, Query};
use crate::modifiers::{ModifierKind, ModifierSource, ModifierTarget};
use crate::projects::{ProjectCancelReason, ProjectTarget};
use crate::replay::{ReplayLog, ReplayRecorder};
use crate::save::WorldSave;
use crate::script::{Bindings, Value};
use crate::test_support::{assert_save_load_trajectory_eq, TempDir};
use crate::types::{CommandError, LoadError, RealmId, WorldEvent};
use crate::ResourceId;
use crate::units::tests::{apply, spawn, war, write_strip, AAA, BBB, CCC, DDD};

const DAY: u64 = 24;
const LOST: Option<ProjectCancelReason> = Some(ProjectCancelReason::TargetLost);

const SCENARIO: &str = r#"{ "rules": { "unit_speed": 500, "initial_stockpile": 50, "recruit_cost": 10,
    "base_daily_income": 0, "province_daily_income": 0, "truce_days": 30 },
  "ai_profiles": { "default": { "declare_war": false, "recruit": false } } }"#;

const VARS: &str = r#"{ "variables": [
    { "name": "state.slots", "type": "fixed", "default": 3 },
    { "name": "realm.a", "type": "fixed" },
    { "name": "realm.lost", "type": "fixed" },
    { "name": "realm.power", "type": "fixed", "default": 1 } ] }"#;

/// `mill` と `forge` が枠 `industry` を分け合い、`port` は別の枠、`fort` は最大レベルだけ、`lab` は枠と最大レベルの両方。
const BUILDINGS: &str = r#"{
  "slot_groups": [ { "id": "industry", "scope": "state", "slots": "state.slots" },
                   { "id": "coast", "scope": "state", "slots": 1 } ],
  "buildings": [
    { "id": "mill", "scope": "state", "slot_group": "industry",
      "effects": [ { "target": "resource_income", "add": 3 } ] },
    { "id": "forge", "scope": "state", "slot_group": "industry",
      "effects": [ { "target": "resource_income", "add": "realm_power()" } ] },
    { "id": "port", "scope": "state", "slot_group": "coast" },
    { "id": "lab", "scope": "state", "slot_group": "industry", "max_level": 1 },
    { "id": "fort", "scope": "province", "max_level": 3,
      "effects": [ { "target": "unit_defense", "mult": 0.5 } ] } ] }"#;

const PROJECTS: &str = r#"{ "groups": [ { "id": "g", "slots": 9 } ], "projects": [
    { "id": "mill", "group": "g", "target_type": "state", "work": 3, "builds": "mill" },
    { "id": "forge", "group": "g", "target_type": "state", "work": 3, "builds": "forge" },
    { "id": "lab", "group": "g", "target_type": "state", "work": 3, "builds": "lab" },
    { "id": "fort", "group": "g", "target_type": "province", "work": 3, "builds": "fort" },
    { "id": "to_forge", "group": "g", "target_type": "state", "work": 2, "removes": "mill", "builds": "forge",
      "on_complete": [ { "effect": "set_variable", "variable": "realm.a", "value": "state.building.forge * 10 + state.building.mill" } ],
      "on_cancel": [ { "effect": "set_variable", "variable": "realm.lost", "value": "realm.lost + 1" } ] },
    { "id": "to_port", "group": "g", "target_type": "state", "work": 2, "removes": "mill", "builds": "port",
      "on_cancel": [ { "effect": "set_variable", "variable": "realm.lost", "value": "realm.lost + 10" } ] },
    { "id": "raze", "group": "g", "target_type": "state", "work": 2, "removes": "mill",
      "on_cancel": [ { "effect": "set_variable", "variable": "realm.lost", "value": "realm.lost + 100" } ] } ] }"#;

/// 決定 `<施設>_<増減>` が、自国のステート (要塞は P1) で `change_building` を実行する。
const EVENTS: &str = r#"{ "decisions": [
    { "id": "mill_up", "name": "x", "effects": [ { "effect": "every", "over": "states", "limit": "state.owner == realm",
      "effects": [ { "effect": "change_building", "id": "mill", "by": "realm.power" } ] } ] },
    { "id": "mill_down", "name": "x", "effects": [ { "effect": "every", "over": "states", "limit": "state.owner == realm",
      "effects": [ { "effect": "change_building", "id": "mill", "by": -1 } ] } ] },
    { "id": "lab_up", "name": "x", "effects": [ { "effect": "every", "over": "states", "limit": "state.owner == realm",
      "effects": [ { "effect": "change_building", "id": "lab", "by": 5 } ] } ] },
    { "id": "fort_up", "name": "x", "effects": [ { "effect": "every", "over": "provinces", "limit": "province.owner == realm",
      "effects": [ { "effect": "change_building", "id": "fort", "by": 9 } ] } ] } ] }"#;

fn buildings() -> String {
    // 強さの式は、その国の変数を読む (ステートの所有国)。
    BUILDINGS.replace("realm_power()", "state.slots")
}

fn dir(files: &[(&str, &str)]) -> TempDir {
    let dir = write_strip(Some(SCENARIO), None);
    std::fs::write(dir.join("data/variables.json"), VARS).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(format!("data/{name}.json")), text).unwrap();
    }
    dir
}

fn load_files(files: &[(&str, &str)]) -> World {
    World::load_from_dir(dir(files)).unwrap_or_else(|e| panic!("{e}"))
}

fn load() -> World {
    load_files(&[("buildings", &buildings()), ("projects", PROJECTS), ("events", EVENTS)])
}

/// `buildings.json` の誤り (`files` は足すファイル)。
fn load_err(buildings: &str, files: &[(&str, &str)]) -> (String, String) {
    let mut all = vec![("buildings", buildings)];
    all.extend_from_slice(files);
    match World::load_from_dir(dir(&all)) {
        Err(LoadError::Script { file, errors }) => (file.replace('\\', "/"), errors.join("\n")),
        Err(e) => (String::new(), e.to_string()),
        Ok(_) => panic!("ロードに成功してしまった: {all:?}"),
    }
}

fn st(i: u16) -> ModifierPlace {
    ModifierPlace::State(StateId(i))
}

fn pr(i: u16) -> ModifierPlace {
    ModifierPlace::Province(ProvinceId(i))
}

fn target(p: ModifierPlace) -> ProjectTarget {
    match p {
        ModifierPlace::State(s) => ProjectTarget::State(s),
        ModifierPlace::Province(p) => ProjectTarget::Province(p),
    }
}

fn b(w: &World, id: &str) -> usize {
    w.buildings().index(id).unwrap()
}

fn level(w: &World, place: ModifierPlace, id: &str) -> u32 {
    w.building_level(place, b(w, id))
}

/// (レベル, 建設中, 取り除き中)。
fn counts(w: &World, place: ModifierPlace, id: &str) -> (u32, u32, u32) {
    let x = w.place_building(place, b(w, id));
    (x.level, x.constructing, x.removing)
}

/// (使用数, 枠の数)。
fn usage(w: &World, place: ModifierPlace, group: &str) -> (u32, u32) {
    let u = w.building_slot_usage(place, w.buildings().group_index(group).unwrap()).unwrap();
    (u.used(), u.slots)
}

/// 効果 `change_building` と同じ経路で、レベルを変える。
fn change(w: &mut World, place: ModifierPlace, id: &str, by: i64) {
    let b = b(w, id) as u16;
    w.change_building(place, b, Fixed::from_int(by), &mut Vec::new()).unwrap();
}

fn start(w: &mut World, realm: RealmId, project: &str, place: ModifierPlace) {
    apply(w, SimCommand::StartProject { realm, project: project.into(), target: target(place) });
}

/// 始められない理由。
fn refused(w: &mut World, realm: RealmId, project: &str, place: ModifierPlace) -> String {
    let before = w.state_hash();
    let cmd = SimCommand::StartProject { realm, project: project.into(), target: target(place) };
    match w.apply_command(cmd) {
        Err(CommandError::ProjectUnavailable { reason, .. }) => {
            assert_eq!(w.state_hash(), before);
            reason
        }
        r => panic!("{r:?}"),
    }
}

fn decide(w: &mut World, realm: RealmId, id: &str) -> Vec<WorldEvent> {
    apply(w, SimCommand::ExecuteDecision { realm, decision: id.into() })
}

fn days(w: &mut World, n: u64) -> Vec<WorldEvent> {
    (0..n * DAY).flat_map(|_| w.step()).collect()
}

fn fx(s: &str) -> Fixed {
    s.parse().unwrap()
}

fn set(w: &mut World, name: &str, key: ScopeKey, v: &str) {
    let i = w.script().variable_index(name).unwrap();
    w.store_variable(i, key, Value::Fixed(fx(v)));
}

fn realm_var(w: &World, name: &str, r: RealmId) -> Fixed {
    match w.variable_value(w.script().variable_index(name).unwrap(), ScopeKey::Realm(r)) {
        Some(Value::Fixed(v)) => v,
        v => panic!("{v:?}"),
    }
}

fn control(w: &mut World, p: u16, r: RealmId) {
    apply(w, SimCommand::SetController { province: ProvinceId(p), realm: r });
}

/// プロジェクトの (完了 / 理由つきの消滅)。
fn outcomes(events: &[WorldEvent]) -> Vec<(String, Option<ProjectCancelReason>)> {
    events
        .iter()
        .filter_map(|e| match e {
            WorldEvent::ProjectCompleted { project, .. } => Some((project.clone(), None)),
            WorldEvent::ProjectCancelled { project, reason, .. } => Some((project.clone(), Some(*reason))),
            _ => None,
        })
        .collect()
}

/// 施設のレベルの変化 (場所, 施設, 前, 後)。
fn changes(events: &[WorldEvent]) -> Vec<(ModifierPlace, String, u32, u32)> {
    events
        .iter()
        .filter_map(|e| match e {
            WorldEvent::BuildingChanged { place, building, from, to } => Some((*place, building.clone(), *from, *to)),
            _ => None,
        })
        .collect()
}

// ---- 1. 完了の目安 (文書の例) ----

/// `docs/m7d2_reference.md` の 1 節にある、ファイル名と JSON の組。
fn reference_files() -> Vec<(String, String)> {
    let text = include_str!("../../../docs/m7d2_reference.md").replace("\r\n", "\n");
    let section = text.split("\n## ").find(|s| s.starts_with("1. ")).unwrap();
    let mut out = Vec::new();
    let mut rest = section;
    while let Some(i) = rest.find("`:\n\n```json\n") {
        let name = rest[..i].rsplit('`').next().unwrap().to_string();
        let body = &rest[i + "`:\n\n```json\n".len()..];
        let end = body.find("\n```").unwrap();
        out.push((name, body[..end].to_string()));
        rest = &body[end..];
    }
    out
}

fn reference_world() -> World {
    let dir = write_strip(Some(SCENARIO), None);
    std::fs::create_dir_all(dir.join("loc")).unwrap();
    for (name, text) in reference_files() {
        std::fs::write(dir.join(name), text).unwrap();
    }
    World::load_from_dir(&*dir).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn the_reference_example_runs_as_written() {
    let names: Vec<_> = reference_files().into_iter().map(|(n, _)| n).collect();
    let files = ["resources", "variables", "buildings", "projects"].map(|n| format!("data/{n}.json"));
    assert_eq!(names[..4], files);
    assert_eq!(names[4], "loc/ja.json");

    let mut w = reference_world();
    let [supply, arms] = ["supply", "arms"].map(|r| w.catalog.resource_by_id(r).unwrap());
    // 開始時の 2 つ: 物資 +4。
    assert_eq!((level(&w, st(3), "civil_factory"), usage(&w, st(3), "industry")), (2, (2, 6)));
    assert_eq!(w.daily_income_of(CCC, supply), fx("5"));
    // 120 日で 1 つ建つ。
    start(&mut w, CCC, "build_civil", st(3));
    assert_eq!((usage(&w, st(3), "industry"), counts(&w, st(3), "civil_factory")), ((3, 6), (2, 1, 0)));
    assert!(changes(&days(&mut w, 119)).is_empty());
    assert_eq!(changes(&days(&mut w, 1)), [(st(3), "civil_factory".into(), 2, 3)]);
    assert_eq!(w.daily_income_of(CCC, supply), fx("7"));
    // 60 日で転換できる。
    start(&mut w, CCC, "convert_to_arms", st(3));
    assert_eq!(usage(&w, st(3), "industry"), (3, 6));
    days(&mut w, 60);
    assert_eq!((level(&w, st(3), "civil_factory"), level(&w, st(3), "arms_factory")), (2, 1));
    assert_eq!((w.daily_income_of(CCC, supply), w.daily_income_of(CCC, arms)), (fx("5"), fx("1")));
    // 要塞は 3 レベルまで。
    for _ in 0..3 {
        start(&mut w, CCC, "build_fort", pr(7));
        days(&mut w, 30);
    }
    assert_eq!(level(&w, pr(7), "fort"), 3);
    assert!(refused(&mut w, CCC, "build_fort", pr(7)).contains("最大レベル"));
    let unit = spawn(&mut w, CCC, 7);
    assert_eq!(w.unit_defense_value(w.unit(unit).unwrap()), fx("1.3"));
}

// ---- 2. 枠と最大レベル ----

#[test]
fn kinds_share_slots_and_construction_reserves_them() {
    let mut w = load();
    change(&mut w, st(1), "mill", 1);
    start(&mut w, AAA, "mill", st(1));
    start(&mut w, AAA, "forge", st(1));
    assert_eq!(usage(&w, st(1), "industry"), (3, 3));
    assert_eq!(refused(&mut w, AAA, "lab", st(1)), "施設の枠 `industry` が空いていません");
    // やめると枠が空く。
    apply(&mut w, SimCommand::CancelProject { realm: AAA, project: "forge".into(), target: target(st(1)) });
    start(&mut w, AAA, "lab", st(1));
    let events = days(&mut w, 3);
    assert_eq!(outcomes(&events), [("lab".into(), None), ("mill".into(), None)]);
    assert_eq!(usage(&w, st(1), "industry"), (3, 3));
    // ほかのステートの枠は別。
    assert_eq!(usage(&w, st(2), "industry"), (0, 3));
    // 式の枠は、変数を変えたその場で増える (小数は切り捨て、負は 0)。
    for (slots, n) in [("4.9", 4), ("-2", 0)] {
        set(&mut w, "state.slots", ScopeKey::State(StateId(1)), slots);
        assert_eq!(usage(&w, st(1), "industry"), (3, n));
    }
    set(&mut w, "state.slots", ScopeKey::State(StateId(1)), "4");
    start(&mut w, AAA, "forge", st(1));
}

#[test]
fn occupied_construction_keeps_its_slot() {
    let mut w = load();
    set(&mut w, "state.slots", ScopeKey::State(StateId(1)), "1");
    war(&mut w, AAA, BBB);
    start(&mut w, AAA, "mill", st(1));
    control(&mut w, 2, BBB);
    assert!(outcomes(&days(&mut w, 5)).is_empty());
    assert_eq!((usage(&w, st(1), "industry"), counts(&w, st(1), "mill")), ((1, 1), (0, 1, 0)));
    // イベントで増やすときも、止まっている建設の分を空けておく。
    decide(&mut w, AAA, "mill_up");
    assert_eq!(level(&w, st(1), "mill"), 0);
    control(&mut w, 2, AAA);
    assert_eq!(outcomes(&days(&mut w, 3)).len(), 1);
    assert_eq!(level(&w, st(1), "mill"), 1);
}

#[test]
fn max_level_counts_construction_and_works_together_with_slots() {
    // 同じ施設を建てる 2 つのプロジェクトで、建設中の分も最大レベルに数える。
    let p = PROJECTS.replace(
        r#""projects": ["#,
        r#""projects": [ { "id": "lab2", "group": "g", "target_type": "state", "work": 3, "builds": "lab" },
             { "id": "fort2", "group": "g", "target_type": "province", "work": 3, "builds": "fort" },"#,
    );
    let mut w = load_files(&[("buildings", &buildings()), ("projects", &p)]);
    start(&mut w, AAA, "lab", st(1));
    assert!(refused(&mut w, AAA, "lab2", st(1)).contains("`lab` は最大レベル"));
    // 最大レベルに余裕があっても、枠がなければ建てられない。
    set(&mut w, "state.slots", ScopeKey::State(StateId(2)), "0");
    assert!(refused(&mut w, BBB, "lab", st(2)).contains("枠 `industry`"));
    // 枠を使わない施設は、最大レベルだけ。
    change(&mut w, pr(1), "fort", 1);
    start(&mut w, AAA, "fort", pr(1));
    start(&mut w, AAA, "fort2", pr(1));
    assert_eq!(counts(&w, pr(1), "fort"), (1, 2, 0));
    days(&mut w, 3);
    assert_eq!(level(&w, pr(1), "fort"), 3);
    assert!(refused(&mut w, AAA, "fort", pr(1)).contains("最大レベル"));
}

#[test]
fn shrinking_slots_keep_what_is_built_and_running() {
    let mut w = load();
    change(&mut w, st(1), "mill", 2);
    start(&mut w, AAA, "forge", st(1));
    set(&mut w, "state.slots", ScopeKey::State(StateId(1)), "1");
    assert_eq!(usage(&w, st(1), "industry"), (3, 1));
    assert_eq!(outcomes(&days(&mut w, 3)), [("forge".into(), None)]);
    assert_eq!(usage(&w, st(1), "industry"), (3, 1));
    assert!(refused(&mut w, AAA, "mill", st(1)).contains("枠 `industry`"));
    // 増やす効果は止まり、超えている分を減らしもしない。
    assert!(changes(&decide(&mut w, AAA, "mill_up")).is_empty());
    assert_eq!(level(&w, st(1), "mill"), 2);
}

// ---- 3. 転換と取り壊し ----

#[test]
fn conversion_inside_a_group_needs_no_free_slot() {
    let mut w = load();
    change(&mut w, st(1), "mill", 3);
    start(&mut w, AAA, "to_forge", st(1));
    let g = w.buildings().group_index("industry").unwrap();
    let u = w.building_slot_usage(st(1), g).unwrap();
    assert_eq!((u.used(), u.constructing, u.converting, u.free()), (3, 0, 1, 0));
    assert_eq!((counts(&w, st(1), "mill"), counts(&w, st(1), "forge")), ((3, 0, 1), (0, 1, 0)));
    let events = days(&mut w, 2);
    // 取り除く → 建てる → `on_complete` (新しいレベルを読む)。
    assert_eq!(changes(&events), [(st(1), "mill".into(), 3, 2), (st(1), "forge".into(), 0, 1)]);
    assert_eq!(realm_var(&w, "realm.a", AAA), fx("12"));
    assert_eq!(usage(&w, st(1), "industry"), (3, 3));
}

#[test]
fn conversion_to_another_group_takes_a_slot_first_and_frees_the_old_one_at_the_end() {
    let mut w = load();
    change(&mut w, st(1), "mill", 3);
    start(&mut w, AAA, "to_port", st(1));
    assert_eq!((usage(&w, st(1), "industry"), usage(&w, st(1), "coast")), ((3, 3), (1, 1)));
    assert!(refused(&mut w, AAA, "forge", st(1)).contains("枠 `industry`"));
    days(&mut w, 2);
    assert_eq!((usage(&w, st(1), "industry"), usage(&w, st(1), "coast")), ((2, 3), (1, 1)));
    // 建てる側の枠が埋まっていれば、始められない。
    assert!(refused(&mut w, AAA, "to_port", st(1)).contains("枠 `coast`"));
}

#[test]
fn one_level_is_not_removed_twice() {
    let mut w = load();
    assert!(refused(&mut w, AAA, "raze", st(1)).contains("`mill` がありません"));
    change(&mut w, st(1), "mill", 1);
    start(&mut w, AAA, "raze", st(1));
    assert!(refused(&mut w, AAA, "to_forge", st(1)).contains("`mill` がありません"));
    change(&mut w, st(1), "mill", 1);
    start(&mut w, AAA, "to_forge", st(1));
    assert_eq!(counts(&w, st(1), "mill"), (2, 0, 2));
    assert_eq!(outcomes(&days(&mut w, 2)).iter().filter(|o| o.1.is_none()).count(), 2);
    assert_eq!((level(&w, st(1), "mill"), level(&w, st(1), "forge")), (0, 1));
    // 0 は持たない。
    assert_eq!(w.building_levels.len(), 1);
}

#[test]
fn projects_whose_building_disappears_are_lost_from_the_highest_number_on_the_next_day() {
    let mut w = load();
    change(&mut w, st(1), "mill", 3);
    // 番号は id の昇順: raze < to_forge < to_port。
    for p in ["to_port", "to_forge", "raze"] {
        start(&mut w, AAA, p, st(1));
    }
    decide(&mut w, AAA, "mill_down");
    assert_eq!(outcomes(&days(&mut w, 1)), [("to_port".into(), LOST)]);
    assert_eq!(realm_var(&w, "realm.lost", AAA), fx("10"));
    // 完成する日にも、適用の直前に確かめる。
    decide(&mut w, AAA, "mill_down");
    assert_eq!(outcomes(&days(&mut w, 1)), [("raze".into(), None), ("to_forge".into(), LOST)]);
    assert_eq!((level(&w, st(1), "mill"), level(&w, st(1), "forge")), (0, 0));
    assert_eq!(realm_var(&w, "realm.lost", AAA), fx("11"));
}

#[test]
fn an_effect_on_the_completion_day_can_take_the_building_of_a_later_project() {
    // `a_burn` の `on_complete` が mill を消し、同じ日に完成するはずの `raze` は失われる。
    let p = PROJECTS.replace(
        r#""projects": ["#,
        r#""projects": [ { "id": "a_burn", "group": "g", "target_type": "state", "work": 2,
             "on_complete": [ { "effect": "change_building", "id": "mill", "by": -9 } ] },"#,
    );
    let mut w = load_files(&[("buildings", &buildings()), ("projects", &p)]);
    change(&mut w, st(1), "mill", 2);
    start(&mut w, AAA, "a_burn", st(1));
    start(&mut w, AAA, "raze", st(1));
    let events = days(&mut w, 2);
    assert_eq!(outcomes(&events), [("a_burn".into(), None), ("raze".into(), LOST)]);
    assert_eq!(changes(&events), [(st(1), "mill".into(), 2, 0)]);
}

#[test]
fn paused_removals_are_lost_too() {
    let mut w = load();
    change(&mut w, st(1), "mill", 1);
    war(&mut w, AAA, BBB);
    start(&mut w, AAA, "raze", st(1));
    control(&mut w, 2, BBB);
    decide(&mut w, AAA, "mill_down");
    assert_eq!(outcomes(&days(&mut w, 1)), [("raze".into(), LOST)]);
}

// ---- 4. 効果 change_building ----

#[test]
fn change_building_stops_at_zero_max_level_and_free_slots_minus_construction() {
    let mut w = load();
    assert!(changes(&decide(&mut w, AAA, "mill_down")).is_empty(), "変わらなければイベントは出ない");
    start(&mut w, AAA, "forge", st(1));
    set(&mut w, "realm.power", ScopeKey::Realm(AAA), "9");
    assert_eq!(changes(&decide(&mut w, AAA, "mill_up")), [(st(1), "mill".into(), 0, 2)]);
    assert_eq!(usage(&w, st(1), "industry"), (3, 3));
    // 小数は 0 に近いほうへ切り捨てる。
    for (power, want) in [("0.9", 2), ("-0.9", 2), ("-1.9", 1)] {
        set(&mut w, "realm.power", ScopeKey::Realm(AAA), power);
        decide(&mut w, AAA, "mill_up");
        assert_eq!(level(&w, st(1), "mill"), want, "{power}");
    }
    // 最大レベルと枠の両方。
    assert_eq!(changes(&decide(&mut w, AAA, "lab_up")), [(st(1), "lab".into(), 0, 1)]);
    // 最大レベルから、建設中の分を引いた残りまで。海と通れない県は対象にならない。
    start(&mut w, AAA, "fort", pr(1));
    let got = changes(&decide(&mut w, AAA, "fort_up"));
    let want = [(pr(1), "fort".into(), 0, 2), (pr(2), "fort".into(), 0, 3), (pr(3), "fort".into(), 0, 3)];
    assert_eq!(got, want);
    days(&mut w, 3);
    assert_eq!((level(&w, pr(1), "fort"), level(&w, st(1), "forge")), (3, 1));
}

#[test]
fn change_building_must_bind_the_place() {
    let events = |id: &str| {
        format!(
            r#"{{ "decisions": [ {{ "id": "x", "name": "x", "effects": [
                {{ "effect": "change_building", "id": "{id}", "by": 1 }} ] }} ] }}"#
        )
    };
    for (id, needle) in [("mill", "state が束縛されていません"), ("fort", "province が束縛されていません"), ("nope", "`nope`")] {
        let e = World::load_from_dir(dir(&[("buildings", &buildings()), ("events", &events(id))]));
        let e = e.err().unwrap().to_string();
        assert!(e.contains(needle), "{e}");
    }
}

// ---- 5. 効果の強さと内訳 ----

#[test]
fn constant_strengths_apply_at_once_and_expressions_from_the_next_evaluation() {
    let mut w = load();
    change(&mut w, st(1), "mill", 2);
    assert_eq!(w.daily_income(AAA), fx("6"), "定数はその場で");
    change(&mut w, st(1), "forge", 1);
    assert_eq!(w.daily_income(AAA), fx("6"), "式は次の日の評価から");
    assert_eq!(w.building_effects(st(1), b(&w, "forge"))[0].1, None);
    days(&mut w, 1);
    assert_eq!(w.daily_income(AAA), fx("9"), "forge = state.slots (3) × 1");
    // 評価済みの値は、レベルが変わっても次の評価まで変わらない。
    set(&mut w, "state.slots", ScopeKey::State(StateId(1)), "5");
    change(&mut w, st(1), "forge", 1);
    assert_eq!(w.daily_income(AAA), fx("9"));
    days(&mut w, 1);
    assert_eq!(w.daily_income(AAA), fx("16"));
    let effects = w.building_effects(st(1), b(&w, "forge"));
    assert_eq!(effects, [(ModifierTarget::new(ModifierKind::ResourceIncome), Some((fx("10"), Fixed::ZERO)))]);
    // 0 になれば、その場で効かなくなる。建て直しても古い値は戻らない。
    change(&mut w, st(1), "forge", -2);
    assert_eq!(w.daily_income(AAA), fx("6"));
    change(&mut w, st(1), "forge", 1);
    assert_eq!(w.daily_income(AAA), fx("6"));

    // 内訳は 1 施設で 1 行 (レベルつき)。
    days(&mut w, 1);
    let x = w.province_income_breakdown(ProvinceId(1), ResourceId::MAIN);
    let rows: Vec<_> = x.contributions.iter().map(|c| (c.modifier.as_str(), c.name.as_str(), c.source.clone())).collect();
    assert_eq!(
        rows,
        [
            ("building.forge", "building.forge", ModifierSource::Building { level: 1 }),
            ("building.mill", "building.mill", ModifierSource::Building { level: 2 })
        ]
    );
    assert_eq!(x.value, w.province_daily_yield(ProvinceId(1))[0]);
}

#[test]
fn several_effects_of_one_building_stay_in_one_row_and_reach_stats() {
    let mods = r#"{ "stats": [ { "id": "supply", "scope": "province", "base": "province.building.camp + 1" } ],
        "modifiers": [ { "id": "zz", "effects": [ { "target": "stat.supply", "add": 1 } ] } ] }"#;
    let data = r#"{ "buildings": [
        { "id": "camp", "scope": "province", "max_level": 5 },
        { "id": "depot", "scope": "province", "max_level": 5, "name": "x.depot", "icon": "unknown_icon",
          "effects": [ { "target": "stat.supply", "add": 2 }, { "target": "stat.supply", "mult": "province.building.camp / 10" } ] } ] }"#;
    let mut w = load_files(&[("modifiers", mods), ("buildings", data)]);
    let s = w.modifiers().stat_index("supply").unwrap();
    change(&mut w, pr(1), "camp", 1);
    change(&mut w, pr(1), "depot", 3);
    days(&mut w, 1);
    // (1 + camp 1 + 2×3) × (1 + 0.1×3)
    assert_eq!(w.stat_value(s, ScopeKey::Province(ProvinceId(1))), Some(fx("10.4")));
    let x = w.stat_breakdown(s, ScopeKey::Province(ProvinceId(1)));
    assert_eq!(x.contributions.len(), 1);
    let c = &x.contributions[0];
    assert_eq!((c.name.as_str(), &c.source), ("x.depot", &ModifierSource::Building { level: 3 }));
    assert_eq!((c.add, c.mult), (fx("6"), fx("0.3")));
    // 施設の効果は、修正値の id としては引けない。
    assert_eq!(w.modifiers().index("building.depot"), None);
    assert_eq!(w.modifiers().named().len(), 1);
    assert_eq!(w.buildings().get(b(&w, "depot")).unwrap().icon.as_deref(), Some("unknown_icon"));
}

#[test]
fn failed_strengths_count_as_zero_and_name_the_building() {
    let data = r#"{ "buildings": [ { "id": "x", "scope": "state", "max_level": 5,
        "effects": [ { "target": "resource_income", "add": "1 / (state.slots - 3)" } ] } ] }"#;
    let mut w = load_files(&[("buildings", data)]);
    change(&mut w, st(1), "x", 2);
    let events = days(&mut w, 1);
    let sources: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            WorldEvent::ScriptEffectFailed { source, .. } => Some(source.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(sources, ["building x (state 1)"]);
    assert_eq!(w.daily_income(AAA), Fixed::ZERO);
}

// ---- 6. 占領・講和・要塞 ----

#[test]
fn income_is_split_by_provinces_while_partly_occupied_and_levels_survive_peace() {
    let mut w = load();
    change(&mut w, st(1), "mill", 3);
    change(&mut w, pr(1), "fort", 2);
    assert_eq!((w.daily_income(AAA), w.daily_income(BBB)), (fx("9"), Fixed::ZERO));
    war(&mut w, AAA, BBB);
    control(&mut w, 1, BBB);
    assert_eq!((w.daily_income(AAA), w.daily_income(BBB)), (fx("6"), fx("3")));
    assert_eq!((level(&w, st(1), "mill"), level(&w, pr(1), "fort")), (3, 2));
    // 道具の合計は、使っている側に数える (ステートは支配する県の多い AAA、要塞は BBB)。
    let totals = w.building_totals();
    let of = |r: RealmId, id: &str| totals[usize::from(r.0)][b(&w, id)];
    assert_eq!((of(AAA, "mill"), of(BBB, "mill"), of(AAA, "fort"), of(BBB, "fort")), (3, 0, 0, 2));
    // 占領した側の部隊も、要塞で守られる。
    let unit = spawn(&mut w, BBB, 1);
    assert_eq!(w.unit_defense_value(w.unit(unit).unwrap()), fx("2"));
    // 割譲しても残り、分け方も変わらない。
    let events = apply(&mut w, SimCommand::MakePeace { a: AAA, b: BBB, terms: PeaceTerms::CedeOccupied });
    assert_eq!(w.province_owner(ProvinceId(1)), BBB);
    assert!(changes(&events).is_empty());
    assert_eq!((level(&w, st(1), "mill"), level(&w, pr(1), "fort")), (3, 2));
    assert_eq!((w.daily_income(AAA), w.daily_income(BBB)), (fx("6"), fx("3")));
    // 併合でも残る。
    apply(&mut w, SimCommand::SetOwner { state: StateId(1), realm: CCC });
    assert_eq!(level(&w, st(1), "mill"), 3);
    assert_eq!((w.daily_income(CCC), w.daily_income(BBB)), (fx("6"), fx("3")), "P1 は占領されたまま");
}

#[test]
fn a_fort_protects_only_units_in_its_province() {
    let mut w = load();
    change(&mut w, pr(4), "fort", 3);
    let (inside, outside) = (spawn(&mut w, BBB, 4), spawn(&mut w, BBB, 5));
    let defense = |w: &World, u| w.unit_defense_value(w.unit(u).unwrap());
    assert_eq!((defense(&w, inside), defense(&w, outside)), (fx("2.5"), Fixed::ONE));
    let x = w.defense_breakdown_at(BBB, ProvinceId(4));
    assert_eq!((x.value, &x.contributions[0].source), (fx("2.5"), &ModifierSource::Building { level: 3 }));
}

// ---- 7. AI ----

#[test]
fn ai_builds_within_limits_and_never_removes_without_a_weight() {
    let mut w = load();
    change(&mut w, st(4), "mill", 1);
    apply(&mut w, SimCommand::SetRealmAi { realm: DDD, enabled: true });
    let events = days(&mut w, 30);
    assert!(!events.iter().any(|e| matches!(e, WorldEvent::AiCommandFailed { .. })), "{events:?}");
    assert_eq!((usage(&w, st(4), "industry"), level(&w, pr(8), "fort")), ((3, 3), 3));
    assert!(!outcomes(&events).iter().any(|(p, _)| p == "raze" || p.starts_with("to_")));
    assert_eq!(w.active_projects(DDD).count(), 0);

    // 重みを書けば、取り除くプロジェクトも選ぶ。プロファイル別の重みだけを書いたときも、ほかのプロファイルでは 0。
    for (weight, razes) in [
        (r#""ai_weight": "9""#, true),
        (r#""ai_weight_by_profile": { "bold": "9" }"#, true),
        (r#""ai_weight_by_profile": { "other": "9" }"#, false),
    ] {
        let p = PROJECTS.replace(r#""id": "raze","#, &format!(r#""id": "raze", {weight},"#));
        let scenario = SCENARIO.replace(r#""default": {"#, r#""bold": {}, "other": {}, "default": {"#);
        let d = dir(&[("buildings", &buildings()), ("projects", &p), ("scenario", &scenario)]);
        let realms = std::fs::read_to_string(d.join("data/realms.json")).unwrap();
        let bold = realms.replace(r#""tag":"DDD""#, r#""tag":"DDD","ai_profile":"bold""#);
        assert_ne!(realms, bold);
        std::fs::write(d.join("data/realms.json"), bold).unwrap();
        let mut w = World::load_from_dir(&d).unwrap();
        change(&mut w, st(4), "mill", 1);
        apply(&mut w, SimCommand::SetRealmAi { realm: DDD, enabled: true });
        let events = days(&mut w, 1);
        let started = |e: &WorldEvent| matches!(e, WorldEvent::ProjectStarted { project, .. } if project == "raze");
        assert_eq!(events.iter().any(started), razes, "{weight}");
    }
}

#[test]
fn reload_starts_from_the_new_initial_levels_and_keeps_the_world_on_failure() {
    let with = |mills: u32| {
        let initial = format!(r#", "initial": [ {{ "state": 1, "levels": {{ "mill": {mills} }} }} ] }}"#);
        format!("{}{initial}", buildings().trim_end().strip_suffix('}').unwrap())
    };
    let d = dir(&[("buildings", &with(1)), ("projects", PROJECTS)]);
    let mut w = World::load_from_dir(&d).unwrap();
    change(&mut w, st(2), "mill", 2);
    std::fs::write(d.join("data/buildings.json"), with(4)).unwrap();
    assert!(w.reload_from_dir(&d).is_err(), "枠は 3");
    assert_eq!((level(&w, st(1), "mill"), level(&w, st(2), "mill")), (1, 2));
    std::fs::write(d.join("data/buildings.json"), with(3)).unwrap();
    w.reload_from_dir(&d).unwrap();
    assert_eq!((level(&w, st(1), "mill"), level(&w, st(2), "mill")), (3, 0));
}

#[test]
fn removal_projects_are_listed_only_where_the_building_stands() {
    let mut w = load();
    let k = w.projects().index("raze").unwrap();
    assert!(!w.project_visible(AAA, k, target(st(1))));
    change(&mut w, st(1), "mill", 1);
    assert!(w.project_visible(AAA, k, target(st(1))));
}

// ---- 8. セーブ・リプレイ・決定論 ----

#[test]
fn save_load_and_replay_match_while_building_paused_and_converting() {
    let setup = |w: &mut World| {
        for (s, n) in [(1, 2), (2, 1), (4, 1)] {
            change(w, st(s), "mill", n);
            change(w, st(s), "forge", 1);
        }
        war(w, AAA, BBB);
        spawn(w, AAA, 3);
        spawn(w, BBB, 4);
        start(w, AAA, "to_forge", st(1));
        start(w, AAA, "to_port", st(1));
        start(w, AAA, "fort", pr(3));
        start(w, BBB, "forge", st(2));
        start(w, BBB, "fort", pr(5));
        control(w, 5, AAA);
        apply(w, SimCommand::SetRealmAi { realm: DDD, enabled: true });
        decide(w, AAA, "mill_down");
    };
    let w = load();
    for t in [5, DAY - 1, DAY + 5, DAY * 2 - 1, DAY * 6] {
        assert_save_load_trajectory_eq(&w, setup, t, DAY * 6);
    }

    let mut a = load();
    let mut rec = ReplayRecorder::start(&mut a, 7);
    let project = |realm, project: &str, place| SimCommand::StartProject { realm, project: project.into(), target: target(place) };
    for cmd in [
        SimCommand::SetRealmAi { realm: DDD, enabled: true },
        SimCommand::ExecuteDecision { realm: AAA, decision: "mill_up".into() },
        project(AAA, "to_forge", st(1)),
        project(AAA, "fort", pr(1)),
    ] {
        rec.apply(&mut a, cmd).unwrap();
    }
    days(&mut a, 8);
    assert_eq!((level(&a, st(1), "forge"), level(&a, pr(1), "fort")), (1, 1));
    let log = rec.finish(&a);
    let mut again = load();
    ReplayLog::run(&mut again, &log).unwrap();
    assert_eq!(again.state_hash(), a.state_hash());
}

#[test]
fn state_hash_covers_levels_and_broken_saves_are_rejected() {
    let mut w = load();
    let h0 = w.state_hash();
    change(&mut w, st(1), "mill", 2);
    let h1 = w.state_hash();
    change(&mut w, st(1), "mill", 1);
    assert!(h0 != h1 && h1 != w.state_hash());
    change(&mut w, st(1), "forge", 1);
    change(&mut w, pr(1), "fort", 1);
    days(&mut w, 1);
    let good = w.to_save();
    assert_eq!(good.buildings.len(), 2, "枠が埋まっていて forge は建たない");
    let broken = |change: &dyn Fn(&mut WorldSave)| {
        let mut s = good.clone();
        change(&mut s);
        let before = w.state_hash();
        let mut x = w.clone();
        assert!(x.apply_save(&s).is_err());
        assert_eq!(x.state_hash(), before);
    };
    broken(&|s| s.buildings[0].building = "nope".into());
    broken(&|s| s.buildings[0].level = 0);
    broken(&|s| s.buildings[0].place = st(1));
    broken(&|s| s.buildings[0].place = pr(9));
    broken(&|s| s.buildings[1].place = st(99));
    broken(&|s| s.buildings.swap(0, 1));
    broken(&|s| s.buildings.push(s.buildings[1].clone()));
    broken(&|s| s.save_format_version = 12);
    // 枠と最大レベルは確かめない (後から減ることがある)。
    let mut over = w.clone();
    over.building_levels.insert((b(&w, "fort") as u16, pr(1).key()), 7);
    let mut x = w.clone();
    x.apply_save(&over.to_save()).unwrap();
    assert_eq!(level(&x, pr(1), "fort"), 7);
}

#[test]
fn v12_saves_are_read_as_having_no_buildings() {
    let mut w = load();
    start(&mut w, AAA, "mill", st(1));
    days(&mut w, 1);
    let text = w.to_save().to_json_pretty();
    assert!(!text.contains(r#""buildings""#), "無ければ書かない");
    let v12 = text.replace(r#""save_format_version": 13"#, r#""save_format_version": 12"#);
    assert_ne!(v12, text);
    let mut x = load();
    change(&mut x, st(2), "mill", 1);
    x.apply_save(&WorldSave::from_json(&v12).unwrap()).unwrap();
    assert_eq!(x.state_hash(), w.state_hash());
    assert_eq!(days(&mut x, 2), days(&mut w, 2));
    assert_eq!((level(&x, st(1), "mill"), level(&x, st(2), "mill")), (1, 0));
}

#[test]
fn definition_order_changes_neither_the_result_nor_the_hash() {
    let mut file: serde_json::Value = serde_json::from_str(&buildings()).unwrap();
    for key in ["slot_groups", "buildings"] {
        file[key].as_array_mut().unwrap().reverse();
    }
    let run = |data: &str| {
        let mut w = load_files(&[("buildings", data), ("projects", PROJECTS), ("events", EVENTS)]);
        decide(&mut w, AAA, "mill_up");
        start(&mut w, AAA, "to_forge", st(1));
        start(&mut w, AAA, "fort", pr(2));
        apply(&mut w, SimCommand::SetRealmAi { realm: DDD, enabled: true });
        let events = days(&mut w, 10);
        (events, w)
    };
    let ((ea, a), (eb, b)) = (run(&buildings()), run(&file.to_string()));
    assert_eq!(ea, eb);
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(a.to_save().buildings, b.to_save().buildings);
    assert_ne!(a.data_hash(), b.data_hash());
    let first = |w: &World| w.buildings().get(w.buildings().definition_order()[0]).unwrap().id.clone();
    assert_eq!((first(&a), first(&b)), ("mill".into(), "fort".into()));
}

#[test]
fn scenarios_without_buildings_keep_their_hashes_and_names() {
    // `building` は、`buildings.json` があるときだけ予約する。
    let vars = r#"{ "variables": [ { "name": "state.building.old", "type": "fixed" } ] }"#;
    let w = load_files(&[("variables", vars)]);
    assert!(!w.buildings().is_present());
    assert!(!w.to_save().to_json_pretty().contains("building"));
    assert_eq!(w.building_lines(None).len(), 1);
    let (file, e) = load_err("{}", &[("variables", vars)]);
    assert!(file.ends_with("variables.json") && e.contains("予約"), "{file}: {e}");
    // ファイルがあれば、中身が空でも data_hash に入る。
    let (none, empty) = (load_files(&[]), load_files(&[("buildings", "{}")]));
    assert_ne!(none.data_hash(), empty.data_hash());
}

// ---- 9. ロードの誤り ----

#[test]
fn definition_errors_are_reported_together() {
    let (file, e) = load_err(
        r#"{ "slot_groups": [ { "id": "g", "scope": "state", "slots": 1 }, { "id": "g", "scope": "realm", "slots": 1 } ],
             "buildings": [
               { "id": "Bad", "scope": "state", "max_level": 1 },
               { "id": "a", "scope": "realm", "max_level": 1 },
               { "id": "b", "scope": "province", "slot_group": "g" },
               { "id": "c", "scope": "state", "slot_group": "nope" },
               { "id": "d", "scope": "state" },
               { "id": "e", "scope": "state", "max_level": 0 },
               { "id": "f", "scope": "state", "max_level": 1, "effects": [ { "target": "unit_defense", "mult": 1 } ] },
               { "id": "f", "scope": "state", "max_level": 1, "effects": [ { "target": "stat.nope", "mult": 1 } ] },
               { "id": "h", "scope": "province", "max_level": 1 } ],
             "initial": [ { "levels": {} }, { "state": 1, "province": 1, "levels": {} }, { "state": 99, "levels": {} },
               { "province": 9, "levels": {} }, { "state": 1, "levels": { "h": 1, "nope": 1 } }, { "state": 1, "levels": {} } ] }"#,
        &[],
    );
    assert!(file.ends_with("data/buildings.json"), "{file}");
    for needle in [
        "`Bad` は英小文字",
        "slot_group `g`: scope は state か province",
        "building `a`: scope は state か province",
        "building `b`: scope が province ですが",
        "`nope` は slot_groups にありません",
        "building `d`: slot_group と max_level の少なくとも片方",
        "building `e`: max_level は 1 以上",
        "building `f`.effects[0]: `unit_defense`",
        "building `f`.effects[0]: 数値 `nope`",
        "initial[0]: state か province のどちらか 1 つ",
        "initial[1]: state か province のどちらか 1 つ",
        "initial[2]: 施設を置けるのは",
        "initial[3]: 施設を置けるのは",
        "initial[4]: 施設 `h` は province に置く",
        "initial[4]: 施設 `nope`",
        "initial[5]: 同じ場所が重複",
    ] {
        assert!(e.contains(needle), "`{needle}` がない:\n{e}");
    }
    for bad in [
        r#"{ "extra": 1 }"#,
        r#"{ "buildings": [ { "id": "a", "scope": "state", "max_level": 1, "cost": 1 } ] }"#,
        r#"{ "buildings": [ { "id": "a", "scope": "state", "max_level": -1 } ] }"#,
        r#"{ "initial": [ { "state": 1, "levels": { "a": 1.5 } } ] }"#,
    ] {
        load_err(bad, &[]);
    }
}

#[test]
fn initial_levels_must_fit_the_slots_and_max_level_after_variables_are_set() {
    let with = |initial: &str| buildings().replacen('{', &format!(r#"{{ "initial": [ {initial} ],"#), 1);
    let (file, e) = load_err(
        &with(r#"{ "state": 1, "levels": { "mill": 2, "forge": 2 } }, { "province": 1, "levels": { "fort": 4 } }"#),
        &[],
    );
    assert!(file.ends_with("buildings.json"), "{file}");
    assert!(e.contains("state 1 の枠 `industry`: レベルの合計 4 が枠の数 3"), "{e}");
    assert!(e.contains("province 1 の `fort` のレベル 4 が max_level 3"), "{e}");
    // 変数の初期値で枠を増やしたステートなら置ける。開始時から式の強さも効く。
    let vars = VARS.replacen(
        "{ \"variables\"",
        r#"{ "initial": [ { "variable": "state.slots", "target": 1, "value": "4" } ], "variables""#,
        1,
    );
    let data = with(r#"{ "state": 1, "levels": { "mill": 2, "forge": 2, "lab": 0 } }"#);
    let w = load_files(&[("buildings", &data), ("variables", &vars)]);
    assert_eq!((usage(&w, st(1), "industry"), w.building_levels.len()), ((4, 4), 2));
    assert_eq!(w.daily_income(AAA), fx("14"), "3 × 2 + 4 × 2");
}

#[test]
fn slot_and_strength_expressions_are_checked() {
    let one = |slots: &str, add: &str| {
        format!(
            r#"{{ "slot_groups": [ {{ "id": "g", "scope": "state", "slots": {slots} }} ],
                 "buildings": [ {{ "id": "a", "scope": "state", "slot_group": "g",
                   "effects": [ {{ "target": "resource_income", "add": {add} }} ] }} ] }}"#
        )
    };
    let (file, e) = load_err(&one(r#""state.slots > 0""#, "1"), &[]);
    assert!(file.ends_with("buildings.json") && e.contains("slot_group `g`.slots") && e.contains("bool"), "{file}: {e}");
    let (_, e) = load_err(&one(r#""province.victory_points""#, "1"), &[]);
    assert!(e.contains("slot_group `g`.slots"), "{e}");
    let (file, e) = load_err(&one("1", r#""state.nope""#), &[]);
    assert!(file.ends_with("buildings.json") && e.contains("building `a`.add") && e.contains("nope"), "{file}: {e}");
}

#[test]
fn strengths_may_read_levels_but_not_loop_through_stats() {
    let data = |a: &str, b: &str| {
        format!(
            r#"{{ "buildings": [
                {{ "id": "a", "scope": "state", "max_level": 9, "effects": [ {{ "target": "stat.x", "add": {a} }} ] }},
                {{ "id": "b", "scope": "state", "max_level": 9, "effects": [ {{ "target": "stat.x", "add": {b} }} ] }} ] }}"#
        )
    };
    let stat = |base: &str| format!(r#"{{ "stats": [ {{ "id": "x", "scope": "state", "base": {base} }} ] }}"#);
    // 数値を通して自分に戻る。
    let (_, e) = load_err(&data(r#""state.stat.x""#, "1"), &[("modifiers", &stat("1"))]);
    assert!(e.contains("state.stat.x -> building a -> state.stat.x"), "{e}");
    // レベルは式では決まらないので、自分のレベルも、互いのレベルも読める。
    let a = r#""if(state.building.a >= 3, 2, 1)""#;
    let mut w = load_files(&[("buildings", &data(a, r#""state.building.a""#)), ("modifiers", &stat("0"))]);
    let x = |w: &World| w.eval_expr("state.stat.x", Bindings::for_key(st(1).key())).unwrap();
    change(&mut w, st(1), "a", 2);
    days(&mut w, 1);
    assert_eq!(x(&w), Value::Fixed(fx("2")), "1 × 2 レベル");
    change(&mut w, st(1), "a", 1);
    change(&mut w, st(1), "b", 1);
    days(&mut w, 1);
    assert_eq!(x(&w), Value::Fixed(fx("9")), "2 × 3 レベル + 3 × 1 レベル");
}

#[test]
fn project_errors_name_the_field() {
    let load = |p: &str| {
        let text = format!(r#"{{ "groups": [ {{ "id": "g", "slots": 1 }} ], "projects": [ {p} ] }}"#);
        match World::load_from_dir(dir(&[("buildings", &buildings()), ("projects", &text)])) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("ロードに成功してしまった: {p}"),
        }
    };
    for (body, needle) in [
        (r#""target_type": "province", "builds": "mill""#, "project `x`.builds"),
        (r#""target_type": "state", "removes": "fort""#, "project `x`.removes"),
        (r#""builds": "mill""#, "target_type を state"),
        (r#""target_type": "state", "builds": "nope""#, "`nope` は buildings.json にありません"),
        (r#""target_type": "state", "builds": "mill", "removes": "mill""#, "同じ施設は書けません"),
    ] {
        let e = load(&format!(r#"{{ "id": "x", "group": "g", "work": 1, {body} }}"#));
        assert!(e.contains(needle), "`{needle}` がない:\n{e}");
    }
}

// ---- 10. 式と道具 ----

#[test]
fn expressions_console_and_lists_show_levels() {
    let mut w = load();
    change(&mut w, st(1), "mill", 1);
    change(&mut w, pr(2), "fort", 2);
    start(&mut w, AAA, "to_forge", st(1));
    start(&mut w, AAA, "mill", st(1));
    let at = |place: ModifierPlace, src: &str| w.eval_expr(src, Bindings::for_key(place.key())).unwrap();
    assert_eq!(at(st(1), "state.building.mill * 2"), Value::Fixed(fx("2")));
    assert_eq!(at(pr(2), "province.building.fort"), Value::Fixed(fx("2")));
    assert_eq!(at(st(1), "sum(provinces, province.building.fort)"), Value::Fixed(fx("2")));
    assert!(w.eval_expr("state.building.fort", Bindings::for_key(st(1).key())).is_err(), "置く場所が違う");

    let list = |w: &World, line: &str| match parse_console_line(w, line) {
        Ok(ConsoleAction::Query(Query::Buildings(p))) => w.building_lines(p).join("\n"),
        r => panic!("{line}: {r:?}"),
    };
    let all = list(&w, "buildings");
    for needle in ["枠 industry: 2 / 3 (建設中 1、転換中 1)", "mill: レベル 1 (建設中 1、取り除き中 1)", "fort: レベル 2 / 3"] {
        assert!(all.contains(needle), "`{needle}` がない:\n{all}");
    }
    let here = list(&w, "buildings 2");
    assert!(here.contains("province 2 P2") && here.contains("state 1 S1"), "{here}");
    assert!(list(&w, "buildings state 2").contains("0 / 3"));
    for bad in ["buildings state", "buildings state 99", "buildings 99", "buildings 1 2", "buildings nope"] {
        assert!(parse_console_line(&w, bad).is_err(), "{bad}");
    }
    assert_eq!(w.building_places(), [st(1), pr(2)]);
    let ids: Vec<_> = w.place_buildings(st(1)).iter().map(|x| x.building).collect();
    assert_eq!(ids, [b(&w, "mill"), b(&w, "forge")], "定義の順");
}
