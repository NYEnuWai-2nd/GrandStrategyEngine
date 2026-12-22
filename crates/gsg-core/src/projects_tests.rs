//! M7d-1 (プロジェクト: 枠・進み・占領での停止・消滅・費用・AI・セーブ・ロードの誤り) の単体テスト。
//! `units_tests.rs` の帯状マップを使う。
//!
//! ```text
//! P1 P2 P3 | P4 P5 P6 | P7 | P8   (AAA=S1 | BBB=S2 | CCC=S3 | DDD=S4)、P9 は海、P10 は通れない (S2)
//! ```

use crate::cession::PeaceTerms;
use crate::command::SimCommand;
use crate::console_parser::{parse_console_line, ConsoleAction, Query};
use crate::fixed::Fixed;
use crate::projects::{ProjectCancelReason, ProjectTarget};
use crate::replay::{ReplayLog, ReplayRecorder};
use crate::save::WorldSave;
use crate::script::{Bindings, ScopeKey, Value};
use crate::test_support::{assert_save_load_trajectory_eq, TempDir};
use crate::types::{CommandError, LoadError, MatchEndReason, MatchOutcome, ParseError, ProvinceId, RealmId, StateId, WorldEvent};
use crate::units::tests::{apply, write_strip, AAA, BBB, CCC, DDD};
use crate::world::World;

const DAY: u64 = 24;
const NONE: ProjectTarget = ProjectTarget::None;

const SCENARIO: &str = r#"{ "rules": { "unit_speed": 500, "initial_stockpile": 50, "recruit_cost": 10,
    "base_daily_income": 0, "province_daily_income": 0, "truce_days": 30 },
  "ai_profiles": { "default": { "declare_war": false, "recruit": false } } }"#;

const VARS: &str = r#"{ "variables": [
    { "name": "state.factories", "type": "fixed" },
    { "name": "realm.a", "type": "fixed" },
    { "name": "realm.b", "type": "fixed" },
    { "name": "realm.slots", "type": "fixed", "default": 2 },
    { "name": "realm.speed", "type": "fixed", "default": 1 } ] }"#;

/// 工場 (ステートが対象) と、研究 2 つ (対象なし。後の方は前の方が前提)。
const FACTORY: &str = r#"{
  "groups": [ { "id": "construction", "slots": "realm.slots" }, { "id": "research", "slots": 1 } ],
  "projects": [
    { "id": "build_factory", "group": "construction", "target_type": "state", "work": 3, "speed": "realm.speed",
      "cost": 20, "refund_permille": 500, "available": "state.factories < 2",
      "on_complete": [ { "effect": "set_variable", "variable": "state.factories", "value": "state.factories + 1" } ],
      "on_cancel": [ { "effect": "set_variable", "variable": "realm.b", "value": "realm.b + 1" } ],
      "ai_weight": "10 - state.factories" },
    { "id": "metal", "group": "research", "work": 2, "once": true,
      "on_complete": [ { "effect": "set_variable", "variable": "realm.a", "value": "realm.a + 1" } ] },
    { "id": "steel", "group": "research", "work": 2, "available": "realm.project_done_count.metal > 0" }
  ] }"#;

fn dir(projects: Option<&str>, events: Option<&str>) -> TempDir {
    let dir = write_strip(Some(SCENARIO), None);
    std::fs::write(dir.join("data/variables.json"), VARS).unwrap();
    // 重みや対象の式で見分けられるように、P1・P4・P7・P8 に勝利点を付ける。
    let path = dir.join("data/provinces.json");
    let mut provinces: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for i in [0, 3, 6, 7] {
        provinces["provinces"][i]["victory_points"] = 1.into();
    }
    std::fs::write(&path, provinces.to_string()).unwrap();
    if let Some(p) = projects {
        std::fs::write(dir.join("data/projects.json"), p).unwrap();
    }
    if let Some(e) = events {
        std::fs::write(dir.join("data/events.json"), e).unwrap();
    }
    dir
}

fn load_with(projects: &str, events: Option<&str>) -> World {
    World::load_from_dir(dir(Some(projects), events)).unwrap_or_else(|e| panic!("{e}"))
}

fn load(projects: &str) -> World {
    load_with(projects, None)
}

fn load_err(projects: &str) -> String {
    match World::load_from_dir(dir(Some(projects), None)) {
        Err(LoadError::Script { file, errors }) => {
            assert!(file.ends_with("projects.json"), "{file}");
            errors.join("\n")
        }
        Err(e) => panic!("想定外のエラー: {e}"),
        Ok(_) => panic!("ロードに成功してしまった"),
    }
}

/// 枠が 9 のグループ `g` に、`projects` を並べる。
fn projects(projects: &str) -> String {
    format!(r#"{{ "groups": [ {{ "id": "g", "slots": 9 }} ], "projects": [ {projects} ] }}"#)
}

fn state(i: u16) -> ProjectTarget {
    ProjectTarget::State(StateId(i))
}

fn province(i: u16) -> ProjectTarget {
    ProjectTarget::Province(ProvinceId(i))
}

fn start(w: &mut World, realm: RealmId, project: &str, target: ProjectTarget) -> Result<Vec<WorldEvent>, CommandError> {
    w.apply_command(SimCommand::StartProject { realm, project: project.into(), target }).map(|r| r.events)
}

fn cancel(w: &mut World, realm: RealmId, project: &str, target: ProjectTarget) -> Result<Vec<WorldEvent>, CommandError> {
    w.apply_command(SimCommand::CancelProject { realm, project: project.into(), target }).map(|r| r.events)
}

/// 始められない理由。
fn refused(w: &mut World, realm: RealmId, project: &str, target: ProjectTarget) -> String {
    let before = w.state_hash();
    match start(w, realm, project, target) {
        Err(CommandError::ProjectUnavailable { reason, .. }) => {
            assert_eq!(w.state_hash(), before, "失敗したコマンドは状態を変えない");
            reason
        }
        r => panic!("{r:?}"),
    }
}

fn days(w: &mut World, n: u64) -> Vec<WorldEvent> {
    (0..n * DAY).flat_map(|_| w.step()).collect()
}

fn fx(s: &str) -> Fixed {
    s.parse().unwrap()
}

fn var(w: &World, name: &str, key: ScopeKey) -> Fixed {
    match w.variable_value(w.script().variable_index(name).unwrap(), key) {
        Some(Value::Fixed(v)) => v,
        v => panic!("{v:?}"),
    }
}

fn realm_var(w: &World, name: &str, r: RealmId) -> Fixed {
    var(w, name, ScopeKey::Realm(r))
}

fn set(w: &mut World, name: &str, r: RealmId, v: &str) {
    let i = w.script().variable_index(name).unwrap();
    w.store_variable(i, ScopeKey::Realm(r), Value::Fixed(fx(v)));
}

fn set_stockpile(w: &mut World, r: RealmId, v: &str) {
    let delta = fx(v) - w.stockpile(r);
    w.add_stockpile(r, delta);
}

fn factories(w: &World, i: u16) -> Fixed {
    var(w, "state.factories", ScopeKey::State(StateId(i)))
}

fn control(w: &mut World, p: u16, r: RealmId) {
    apply(w, SimCommand::SetController { province: ProvinceId(p), realm: r });
}

fn war(w: &mut World, a: RealmId, b: RealmId) {
    apply(w, SimCommand::DeclareWar { a, b });
}

fn ai(w: &mut World, r: RealmId) {
    apply(w, SimCommand::SetRealmAi { realm: r, enabled: true });
}

fn progress(w: &World, r: RealmId) -> Vec<Fixed> {
    w.active_projects(r).map(|a| a.progress).collect()
}

fn eval(w: &World, r: RealmId, src: &str) -> Fixed {
    match w.eval_expr(src, Bindings::realm(r)).unwrap() {
        Value::Fixed(v) => v,
        v => panic!("{v:?}"),
    }
}

/// (完了 / 理由つきの消滅) を起きた順に並べる。
fn outcomes(events: &[WorldEvent]) -> Vec<(RealmId, String, ProjectTarget, Option<ProjectCancelReason>)> {
    events
        .iter()
        .filter_map(|e| match e {
            WorldEvent::ProjectCompleted { realm, project, target } => Some((*realm, project.clone(), *target, None)),
            WorldEvent::ProjectCancelled { realm, project, target, reason } => {
                Some((*realm, project.clone(), *target, Some(*reason)))
            }
            _ => None,
        })
        .collect()
}

fn started(events: &[WorldEvent]) -> Vec<(RealmId, String, ProjectTarget)> {
    events
        .iter()
        .filter_map(|e| match e {
            WorldEvent::ProjectStarted { realm, project, target } => Some((*realm, project.clone(), *target)),
            _ => None,
        })
        .collect()
}

fn failures(events: &[WorldEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            WorldEvent::ScriptEffectFailed { source, .. } => Some(source.clone()),
            _ => None,
        })
        .collect()
}

// ---- 1. 完了の目安 ----

#[test]
fn factory_costs_resources_takes_days_and_then_applies_its_effect() {
    let mut w = load(FACTORY);
    let k = w.projects().index("build_factory").unwrap();
    assert_eq!(w.project_remaining_days(AAA, k, state(1)), Some(3));
    assert_eq!(started(&start(&mut w, AAA, "build_factory", state(1)).unwrap()).len(), 1);
    assert_eq!(w.stockpile(AAA), fx("30"));
    assert!(outcomes(&days(&mut w, 2)).is_empty());
    assert_eq!((progress(&w, AAA), factories(&w, 1)), (vec![fx("2")], Fixed::ZERO));
    assert_eq!(w.project_remaining_days(AAA, k, state(1)), Some(1));
    let events = days(&mut w, 1);
    assert_eq!(outcomes(&events), [(AAA, "build_factory".into(), state(1), None)]);
    assert!(failures(&events).is_empty());
    assert_eq!(factories(&w, 1), Fixed::ONE);
    assert_eq!((w.project_done_count(AAA, k), w.project_active_count(AAA, k)), (1, 0));
    assert_eq!(w.stockpile(AAA), fx("30"));
}

#[test]
fn speed_is_evaluated_daily_floors_at_zero_and_does_not_carry_over() {
    let mut w = load(FACTORY);
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    let k = w.projects().index("build_factory").unwrap();
    set(&mut w, "realm.speed", AAA, "0.75");
    assert_eq!(w.project_remaining_days(AAA, k, state(1)), Some(4));
    days(&mut w, 1);
    assert_eq!(progress(&w, AAA), [fx("0.75")]);
    set(&mut w, "realm.speed", AAA, "-5");
    assert_eq!(w.project_remaining_days(AAA, k, state(1)), None);
    days(&mut w, 1);
    assert_eq!(progress(&w, AAA), [fx("0.75")]);
    set(&mut w, "realm.speed", AAA, "100");
    assert_eq!(outcomes(&days(&mut w, 1)).len(), 1);
    // 余りは次のものへ持ち越さない。
    set(&mut w, "realm.speed", AAA, "1");
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    days(&mut w, 1);
    assert_eq!(progress(&w, AAA), [Fixed::ONE]);
}

#[test]
fn failed_speed_stops_progress_and_is_reported_once_a_day() {
    let mut w = load(&projects(r#"{ "id": "x", "group": "g", "work": 5, "speed": "1 / realm.a" }"#));
    start(&mut w, AAA, "x", NONE).unwrap();
    let events = days(&mut w, 3);
    assert_eq!(failures(&events), vec!["project x speed".to_string(); 3]);
    assert_eq!(progress(&w, AAA), [Fixed::ZERO]);
}

// ---- 2. 枠 ----

#[test]
fn slots_limit_starts_per_group_but_never_drop_running_projects() {
    let mut w = load(FACTORY);
    set(&mut w, "realm.slots", AAA, "1.9");
    apply(&mut w, SimCommand::SetOwner { state: StateId(4), realm: AAA });
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    assert_eq!(refused(&mut w, AAA, "build_factory", state(4)), "枠が空いていません");
    // ほかのグループの枠は別。
    start(&mut w, AAA, "metal", NONE).unwrap();
    set(&mut w, "realm.slots", AAA, "2");
    start(&mut w, AAA, "build_factory", state(4)).unwrap();
    // 枠が減っても (負なら 0) 続き、終わるまで新しいものは始められない。
    set(&mut w, "realm.slots", AAA, "-3");
    assert_eq!(w.project_slots(AAA, 0), Ok(0));
    assert_eq!(outcomes(&days(&mut w, 3)).len(), 3);
    assert_eq!(refused(&mut w, AAA, "build_factory", state(1)), "枠が空いていません");
}

#[test]
fn ai_reuses_a_slot_on_the_day_it_is_freed_and_starts_one_a_day() {
    let mut w = load(&projects(
        r#"{ "id": "x", "group": "g", "work": 2 }, { "id": "never", "group": "g", "work": 2, "ai_weight": "0" }"#,
    )
    .replace(r#""slots": 9"#, r#""slots": 1"#));
    ai(&mut w, AAA);
    assert_eq!(started(&days(&mut w, 1)).len(), 1);
    let events = days(&mut w, 1);
    assert!(outcomes(&events).is_empty() && started(&events).is_empty());
    let events = days(&mut w, 1);
    assert_eq!((outcomes(&events).len(), started(&events).len()), (1, 1));
}

// ---- 3. 占領と喪失 ----

#[test]
fn occupation_of_part_of_a_state_pauses_and_recapture_resumes() {
    let mut w = load(FACTORY);
    war(&mut w, AAA, BBB);
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    days(&mut w, 1);
    control(&mut w, 2, BBB);
    let k = w.projects().index("build_factory").unwrap();
    assert_eq!(w.project_occupied_province(AAA, state(1)), Some(ProvinceId(2)));
    assert_eq!(w.project_remaining_days(AAA, k, state(1)), None);
    assert!(outcomes(&days(&mut w, 5)).is_empty());
    assert_eq!(progress(&w, AAA), [Fixed::ONE]);
    // 止まっていても枠は使ったまま。
    assert_eq!(w.project_group_active(AAA, 0), 1);
    control(&mut w, 2, AAA);
    assert!(outcomes(&days(&mut w, 1)).is_empty());
    assert_eq!(outcomes(&days(&mut w, 1)).len(), 1);
}

#[test]
fn losing_part_of_a_state_in_peace_removes_it_and_runs_on_cancel_once_without_refund() {
    let mut w = load(FACTORY);
    war(&mut w, AAA, BBB);
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    days(&mut w, 1);
    control(&mut w, 2, BBB);
    apply(&mut w, SimCommand::MakePeace { a: AAA, b: BBB, terms: PeaceTerms::CedeOccupied });
    assert_eq!(w.province_owner(ProvinceId(2)), BBB);
    let events = days(&mut w, 3);
    let lost = Some(ProjectCancelReason::TargetLost);
    assert_eq!(outcomes(&events), [(AAA, "build_factory".into(), state(1), lost)]);
    assert_eq!(realm_var(&w, "realm.b", AAA), Fixed::ONE);
    assert_eq!(w.stockpile(AAA), fx("30"), "費用は返らない");
    assert_eq!(factories(&w, 1), Fixed::ZERO);
}

#[test]
fn white_peace_returns_the_province_and_the_project_resumes() {
    let mut w = load(FACTORY);
    war(&mut w, AAA, BBB);
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    control(&mut w, 2, BBB);
    days(&mut w, 2);
    apply(&mut w, SimCommand::MakePeace { a: AAA, b: BBB, terms: PeaceTerms::White });
    assert_eq!(outcomes(&days(&mut w, 3)), [(AAA, "build_factory".into(), state(1), None)]);
}

#[test]
fn the_owner_becoming_a_vassal_or_falling_removes_projects_without_on_cancel() {
    let gone = Some(ProjectCancelReason::RealmGone);
    for vassal in [true, false] {
        let mut w = load(FACTORY);
        start(&mut w, AAA, "build_factory", state(1)).unwrap();
        start(&mut w, AAA, "metal", NONE).unwrap();
        if vassal {
            apply(&mut w, SimCommand::SetParent { realm: AAA, parent: Some(BBB) });
        } else {
            apply(&mut w, SimCommand::Annex { target: AAA, by: BBB });
        }
        let events = days(&mut w, 1);
        assert_eq!(
            outcomes(&events),
            [(AAA, "build_factory".into(), state(1), gone), (AAA, "metal".into(), NONE, gone)]
        );
        assert_eq!(realm_var(&w, "realm.b", AAA), Fixed::ZERO);
        assert!(matches!(start(&mut w, AAA, "metal", NONE), Err(CommandError::ProjectUnavailable { .. })));
    }
}

#[test]
fn vassal_land_counts_as_the_overlords() {
    let mut w = load(FACTORY);
    apply(&mut w, SimCommand::SetParent { realm: DDD, parent: Some(AAA) });
    let k = w.projects().index("build_factory").unwrap();
    assert_eq!(w.project_targets(AAA, k), [state(1), state(4)]);
    start(&mut w, AAA, "build_factory", state(4)).unwrap();
    assert_eq!(refused(&mut w, DDD, "build_factory", state(4)), "宗主のいる陣営は始められません");
    assert_eq!(outcomes(&days(&mut w, 3)).len(), 1);
}

#[test]
fn realm_targets_bind_other_and_disappear_when_the_target_loses_independence() {
    let p = projects(
        r#"{ "id": "aid", "group": "g", "target_type": "realm", "work": 2, "available": "other.a < 5",
             "on_complete": [ { "effect": "with", "realm": "other",
               "effects": [ { "effect": "set_variable", "variable": "realm.a", "value": "root.b + 7" } ] } ],
             "on_cancel": [ { "effect": "set_variable", "variable": "realm.b", "value": "realm.b + 1" } ] }"#,
    );
    let mut w = load(&p);
    let target = ProjectTarget::Realm;
    refused(&mut w, AAA, "aid", target(AAA));
    start(&mut w, AAA, "aid", target(CCC)).unwrap();
    start(&mut w, AAA, "aid", target(DDD)).unwrap();
    days(&mut w, 1);
    apply(&mut w, SimCommand::SetParent { realm: DDD, parent: Some(BBB) });
    let events = days(&mut w, 1);
    assert_eq!(
        outcomes(&events),
        [
            (AAA, "aid".into(), target(CCC), None),
            (AAA, "aid".into(), target(DDD), Some(ProjectCancelReason::TargetLost))
        ]
    );
    assert_eq!((realm_var(&w, "realm.a", CCC), realm_var(&w, "realm.b", AAA)), (fx("7"), Fixed::ONE));
    assert_eq!(refused(&mut w, AAA, "aid", target(CCC)), "条件を満たしていません");
    refused(&mut w, AAA, "aid", target(DDD));
}

// ---- 4. 始める条件・費用・返金・前提 ----

#[test]
fn starting_checks_targets_costs_duplicates_and_conditions() {
    let mut w = load(FACTORY);
    assert!(matches!(start(&mut w, AAA, "nope", NONE), Err(CommandError::UnknownProject(_))));
    assert_eq!(refused(&mut w, AAA, "build_factory", NONE), "対象の種類が違います");
    assert_eq!(refused(&mut w, AAA, "build_factory", state(2)), "自国の領土ではありません");
    refused(&mut w, AAA, "build_factory", state(99));
    control(&mut w, 3, BBB);
    assert_eq!(refused(&mut w, AAA, "build_factory", state(1)), "占領されています");
    control(&mut w, 3, AAA);
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    assert_eq!(refused(&mut w, AAA, "build_factory", state(1)), "同じ対象で進めています");
    set_stockpile(&mut w, BBB, "19");
    refused(&mut w, BBB, "build_factory", state(2));
    set_stockpile(&mut w, BBB, "20");
    // P10 (通れない県) は、ステートの対象の判定に入らない。
    start(&mut w, BBB, "build_factory", state(2)).unwrap();
    assert_eq!(w.stockpile(BBB), Fixed::ZERO);

    let mut w = load(&projects(r#"{ "id": "fort", "group": "g", "target_type": "province", "work": 1 }"#));
    let k = w.projects().index("fort").unwrap();
    assert_eq!(w.project_targets(BBB, k), [province(4), province(5), province(6)]);
    for p in [0, 1, 9, 10, 99] {
        refused(&mut w, BBB, "fort", province(p));
    }
}

#[test]
fn a_state_without_land_is_never_a_target() {
    let d = dir(Some(FACTORY), None);
    let path = d.join("data/provinces.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut provinces: serde_json::Value = serde_json::from_str(&text).unwrap();
    provinces["provinces"][7]["kind"] = "impassable".into(); // P8 (S4 のただ 1 つの県)
    std::fs::write(&path, provinces.to_string()).unwrap();
    let mut w = World::load_from_dir(d).unwrap_or_else(|e| panic!("{e}"));
    let k = w.projects().index("build_factory").unwrap();
    assert_eq!(w.project_targets(AAA, k), [state(1)]);
    refused(&mut w, AAA, "build_factory", state(4));
}

#[test]
fn cancelling_refunds_and_runs_on_cancel() {
    let mut w = load(FACTORY);
    assert!(matches!(
        cancel(&mut w, AAA, "build_factory", state(1)),
        Err(CommandError::ProjectNotActive(_))
    ));
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    days(&mut w, 1);
    let events = cancel(&mut w, AAA, "build_factory", state(1)).unwrap();
    let by_self = Some(ProjectCancelReason::Cancelled);
    assert_eq!(outcomes(&events), [(AAA, "build_factory".into(), state(1), by_self)]);
    assert_eq!((w.stockpile(AAA), realm_var(&w, "realm.b", AAA)), (fx("40"), Fixed::ONE));
    // 進みは残らない。
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    assert_eq!(progress(&w, AAA), [Fixed::ZERO]);
}

#[test]
fn refund_is_cut_at_the_resource_cap() {
    let d = dir(Some(FACTORY), None);
    let scenario = SCENARIO.replace(r#""initial_stockpile": 50"#, r#""initial_stockpile": 50, "max_stockpile": 50"#);
    std::fs::write(d.join("data/scenario.json"), scenario).unwrap();
    let mut w = World::load_from_dir(d).unwrap_or_else(|e| panic!("{e}"));
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    set_stockpile(&mut w, AAA, "45");
    cancel(&mut w, AAA, "build_factory", state(1)).unwrap();
    assert_eq!(w.stockpile(AAA), fx("50"));
}

#[test]
fn once_and_prerequisites_follow_the_completion_count() {
    let mut w = load(FACTORY);
    assert_eq!(refused(&mut w, AAA, "steel", NONE), "条件を満たしていません");
    start(&mut w, AAA, "metal", NONE).unwrap();
    assert_eq!(eval(&w, AAA, "realm.project_active_count.metal"), Fixed::ONE);
    days(&mut w, 2);
    assert_eq!(eval(&w, AAA, "realm.project_done_count.metal"), Fixed::ONE);
    assert_eq!(eval(&w, AAA, "realm.project_active_count.metal"), Fixed::ZERO);
    assert_eq!(eval(&w, BBB, "realm.project_done_count.metal"), Fixed::ZERO);
    assert_eq!(refused(&mut w, AAA, "metal", NONE), "完了済みです (1 回だけ)");
    let metal = w.projects().index("metal").unwrap();
    assert!(!w.project_visible(AAA, metal, NONE));
    start(&mut w, AAA, "steel", NONE).unwrap();
    days(&mut w, 2);
    start(&mut w, AAA, "steel", NONE).unwrap();
}

#[test]
fn once_blocks_a_second_target_while_the_first_is_running() {
    let mut w = load(&projects(r#"{ "id": "fort", "group": "g", "target_type": "province", "work": 9, "once": true }"#));
    start(&mut w, AAA, "fort", province(1)).unwrap();
    assert_eq!(refused(&mut w, AAA, "fort", province(2)), "別の対象で進めています (1 回だけ)");
    cancel(&mut w, AAA, "fort", province(1)).unwrap();
    start(&mut w, AAA, "fort", province(2)).unwrap();
}

#[test]
fn after_the_match_is_decided_nothing_advances_or_starts_but_cancelling_still_works() {
    let mut w = load(FACTORY);
    start(&mut w, AAA, "build_factory", state(1)).unwrap();
    days(&mut w, 1);
    let before = progress(&w, AAA);
    w.match_outcome = Some(MatchOutcome { winner: Some(AAA), reason: MatchEndReason::LandControl, tick: 24 });
    ai(&mut w, BBB);
    let events = days(&mut w, 3);
    assert!(outcomes(&events).is_empty() && started(&events).is_empty(), "{events:?}");
    assert_eq!(progress(&w, AAA), before);
    assert_eq!(refused(&mut w, AAA, "metal", NONE), "決着がついています");
    let events = cancel(&mut w, AAA, "build_factory", state(1)).unwrap();
    assert_eq!(outcomes(&events).len(), 1);
}

#[test]
fn completion_effects_trigger_on_actions() {
    let p = projects(
        r#"{ "id": "x", "group": "g", "target_type": "province", "work": 1,
             "on_complete": [ { "effect": "set_province_controller", "controller": "@BBB" } ] }"#,
    );
    let events = r#"{ "on_actions": { "on_province_controller_changed": [
        { "effect": "set_variable", "variable": "realm.a", "value": "realm.a + 1" } ] } }"#;
    let mut w = load_with(&p, Some(events));
    war(&mut w, AAA, BBB);
    start(&mut w, AAA, "x", province(1)).unwrap();
    days(&mut w, 1);
    // 前の支配者と新しい支配者で 1 回ずつ。
    assert_eq!([AAA, BBB, CCC].map(|r| realm_var(&w, "realm.a", r)), [Fixed::ONE, Fixed::ONE, Fixed::ZERO]);
}

// ---- 5. 同じ日の完了 ----

#[test]
fn same_day_completions_recheck_targets_removed_by_earlier_effects() {
    // 番号は id の昇順なので、`a_*` の効果が先に適用される。
    let p = projects(
        r#"{ "id": "a_annex", "group": "g", "work": 2, "on_complete": [ { "effect": "annex", "target": "@BBB" } ] },
           { "id": "a_give", "group": "g", "target_type": "state", "work": 2,
             "on_complete": [ { "effect": "set_state_owner", "owner": "@CCC" } ] },
           { "id": "b_build", "group": "g", "target_type": "state", "work": 2,
             "on_complete": [ { "effect": "set_variable", "variable": "state.factories", "value": "1" } ],
             "on_cancel": [ { "effect": "set_variable", "variable": "realm.b", "value": "realm.b + 1" } ] },
           { "id": "c_deal", "group": "g", "target_type": "realm", "work": 2,
             "on_complete": [ { "effect": "set_variable", "variable": "realm.a", "value": "9" } ],
             "on_cancel": [ { "effect": "set_variable", "variable": "realm.b", "value": "realm.b + 10" } ] }"#,
    );
    let (lost, gone) = (Some(ProjectCancelReason::TargetLost), Some(ProjectCancelReason::RealmGone));

    // 対象のステートが、同じ日の前の効果で他国のものになる。
    let mut w = load(&p);
    start(&mut w, DDD, "a_give", state(4)).unwrap();
    apply(&mut w, SimCommand::SetOwner { state: StateId(1), realm: DDD });
    start(&mut w, DDD, "b_build", state(4)).unwrap();
    let got = outcomes(&days(&mut w, 2));
    assert_eq!(got, [(DDD, "a_give".into(), state(4), None), (DDD, "b_build".into(), state(4), lost)]);
    assert_eq!((factories(&w, 4), realm_var(&w, "realm.b", DDD)), (Fixed::ZERO, Fixed::ONE));

    // 相手国と、ほかの陣営そのものが、同じ日の前の効果で消える。
    let mut w = load(&p);
    start(&mut w, AAA, "a_annex", NONE).unwrap();
    start(&mut w, AAA, "c_deal", ProjectTarget::Realm(BBB)).unwrap();
    start(&mut w, BBB, "b_build", state(2)).unwrap();
    let got = outcomes(&days(&mut w, 2));
    assert_eq!(
        got,
        [
            (AAA, "a_annex".into(), NONE, None),
            (AAA, "c_deal".into(), ProjectTarget::Realm(BBB), lost),
            (BBB, "b_build".into(), state(2), gone)
        ]
    );
    assert_eq!((realm_var(&w, "realm.a", AAA), realm_var(&w, "realm.b", AAA)), (Fixed::ZERO, fx("10")));
    assert_eq!((factories(&w, 2), realm_var(&w, "realm.b", BBB)), (Fixed::ZERO, Fixed::ZERO));
}

#[test]
fn same_day_completions_do_not_change_each_others_progress() {
    let p = projects(
        r#"{ "id": "a", "group": "g", "work": 1,
             "on_complete": [ { "effect": "set_variable", "variable": "realm.speed", "value": "50" } ] },
           { "id": "b", "group": "g", "work": 10, "speed": "realm.speed" }"#,
    );
    let mut w = load(&p);
    start(&mut w, AAA, "a", NONE).unwrap();
    start(&mut w, AAA, "b", NONE).unwrap();
    days(&mut w, 1);
    assert_eq!(progress(&w, AAA), [Fixed::ONE]);
}

// ---- 6. 定義の書き順と AI の選び方 ----

#[test]
fn definition_order_only_decides_ai_ties() {
    let one = r#"{ "id": "one", "group": "g", "target_type": "province", "work": 3, "speed": "realm.speed",
        "on_complete": [ { "effect": "set_variable", "variable": "realm.a", "value": "realm.a * 2 + 1" } ],
        "ai_weight": "if(realm.slots == 5, 0, 1)" }"#;
    let two = r#"{ "id": "two", "group": "g", "work": 3,
        "on_complete": [ { "effect": "set_variable", "variable": "realm.a", "value": "realm.a * 3 + 2" } ],
        "ai_weight": "if(realm.slots == 5, 0, 1)" }"#;
    let run = |order: [&str; 2], with_ai: bool| {
        let mut w = load(&projects(&order.join(",")));
        if with_ai {
            ai(&mut w, AAA);
        } else {
            for (project, target) in [("two", NONE), ("one", province(3)), ("one", province(1))] {
                start(&mut w, AAA, project, target).unwrap();
            }
        }
        let events = days(&mut w, 1);
        let first = started(&events);
        days(&mut w, 6);
        (w.data_hash(), w.state_hash(), w.to_save().to_json_pretty(), first)
    };
    let (d1, s1, j1, _) = run([one, two], false);
    let (d2, s2, j2, _) = run([two, one], false);
    assert_ne!(d1, d2);
    assert_eq!(s1, s2);
    let hash = |d: u64| crate::format_hash(d);
    assert_eq!(j1.replace(&hash(d1), "x"), j2.replace(&hash(d2), "x"));
    // AI の同点は、定義の順、次に対象の ID が小さい順。
    assert_eq!(run([one, two], true).3, [(AAA, "one".into(), province(1))]);
    assert_eq!(run([two, one], true).3, [(AAA, "two".into(), NONE)]);
}

#[test]
fn ai_picks_the_best_weight_it_can_afford_and_only_targets_it_may_use() {
    let p = projects(
        r#"{ "id": "dear", "group": "g", "work": 9, "cost": 60, "ai_weight": "100" },
           { "id": "fort", "group": "g", "target_type": "province", "work": 9, "cost": 10,
             "ai_weight": "if(province.victory_points > 0, 1, 2)" }"#,
    );
    let mut w = load(&p);
    ai(&mut w, AAA);
    war(&mut w, AAA, BBB);
    control(&mut w, 2, BBB);
    // 重みは勝利点のある P1 だけ低く、P2 は占領中なので P3。費用 60 は払えないので飛ばす。
    let events = days(&mut w, 1);
    assert_eq!(started(&events), [(AAA, "fort".into(), province(3))]);
    assert!(!events.iter().any(|e| matches!(e, WorldEvent::AiCommandFailed { .. })));
}

#[test]
fn ai_target_index_matches_the_start_conditions() {
    let mut w = load(FACTORY);
    apply(&mut w, SimCommand::SetParent { realm: DDD, parent: Some(AAA) });
    war(&mut w, AAA, BBB);
    control(&mut w, 5, AAA);
    let k = w.projects().index("build_factory").unwrap();
    for r in [AAA, BBB, CCC, DDD] {
        ai(&mut w, r);
    }
    let expected: Vec<_> = [AAA, BBB, CCC]
        .into_iter()
        .filter_map(|r| w.project_targets(r, k).first().map(|&t| (r, "build_factory".to_string(), t)))
        .collect();
    assert_eq!(expected.len(), 2);
    let events = days(&mut w, 1);
    let got: Vec<_> = started(&events).into_iter().filter(|x| x.1 == "build_factory").collect();
    assert_eq!(got, expected);
}

// ---- 7. セーブとリプレイ ----

#[test]
fn save_load_and_replay_match_while_running_paused_and_just_before_completion() {
    let setup = |w: &mut World| {
        war(w, AAA, BBB);
        for (r, s) in [(AAA, 1), (BBB, 2), (CCC, 3)] {
            start(w, r, "build_factory", state(s)).unwrap();
        }
        start(w, AAA, "metal", NONE).unwrap();
        control(w, 5, AAA);
        ai(w, DDD);
    };
    let w = load(FACTORY);
    // 途中 (1 日目)、完了の直前 (3 日目の最後の tick の前)、片方が止まったまま完了した後。
    for t in [DAY + 5, DAY * 3 - 1, DAY * 6] {
        assert_save_load_trajectory_eq(&w, setup, t, DAY * 8);
    }

    let mut a = load(FACTORY);
    let mut rec = ReplayRecorder::start(&mut a, 7);
    for cmd in [
        SimCommand::SetRealmAi { realm: DDD, enabled: true },
        SimCommand::StartProject { realm: AAA, project: "build_factory".into(), target: state(1) },
        SimCommand::StartProject { realm: BBB, project: "build_factory".into(), target: state(2) },
        SimCommand::StartProject { realm: AAA, project: "metal".into(), target: NONE },
        SimCommand::CancelProject { realm: BBB, project: "build_factory".into(), target: state(2) },
    ] {
        rec.apply(&mut a, cmd).unwrap();
    }
    days(&mut a, 8);
    assert!(factories(&a, 4) > Fixed::ZERO && factories(&a, 1) > Fixed::ZERO);
    let log = rec.finish(&a);
    let text = serde_json::to_string(&log).unwrap();
    assert!(text.contains(r#""project":"build_factory","target":{"state":1}"#), "{text}");
    let mut again = load(FACTORY);
    ReplayLog::run(&mut again, &serde_json::from_str(&text).unwrap()).unwrap();
    assert_eq!(again.state_hash(), a.state_hash());
}

#[test]
fn state_hash_covers_projects_and_broken_saves_are_rejected() {
    let mut w = load(FACTORY);
    let h0 = w.state_hash();
    start(&mut w, AAA, "metal", NONE).unwrap();
    assert_ne!(w.state_hash(), h0);
    start(&mut w, BBB, "build_factory", state(2)).unwrap();
    days(&mut w, 2);
    let good = w.to_save();
    assert_eq!((good.active_projects.len(), good.project_done.len()), (1, 1));
    let broken = |change: &dyn Fn(&mut WorldSave)| {
        let mut s = good.clone();
        change(&mut s);
        let before = w.clone();
        let mut x = w.clone();
        assert!(x.apply_save(&s).is_err());
        assert_eq!(x.state_hash(), before.state_hash());
    };
    broken(&|s| s.active_projects[0].project = "nope".into());
    broken(&|s| s.active_projects[0].target = NONE);
    broken(&|s| s.active_projects[0].target = state(99));
    broken(&|s| s.active_projects[0].realm = RealmId(99));
    broken(&|s| s.active_projects[0].progress = fx("3"));
    broken(&|s| s.active_projects[0].progress = fx("-1"));
    broken(&|s| s.active_projects[0].start_day = 999);
    broken(&|s| s.active_projects.push(s.active_projects[0].clone()));
    broken(&|s| s.project_done[0].count = 0);
    broken(&|s| s.project_done[0].project = "nope".into());
    broken(&|s| s.save_format_version = 11);
}

// ---- 8. 定義のないシナリオ ----

#[test]
fn scenarios_without_projects_keep_their_saves_and_read_v11() {
    let mut w = World::load_from_dir(dir(None, None)).unwrap();
    assert!(!w.projects().is_present());
    days(&mut w, 2);
    let text = w.to_save().to_json_pretty();
    assert!(!text.contains("project"));
    let v11 = text.replace(r#""save_format_version": 12"#, r#""save_format_version": 11"#);
    assert_ne!(v11, text);
    let mut x = w.clone();
    days(&mut x, 1);
    x.apply_save(&WorldSave::from_json(&v11).unwrap()).unwrap();
    assert_eq!(x.state_hash(), w.state_hash());
    assert!(matches!(start(&mut w, AAA, "x", NONE), Err(CommandError::UnknownProject(_))));

    // ファイルがあれば、中身が空でも data_hash に入る。
    let empty = load(r#"{}"#);
    assert_ne!(empty.data_hash(), w.data_hash());
}

#[test]
fn bundled_scenarios_keep_their_data_hashes() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    for (path, hash) in [
        ("", "0x412409b7a4d549b9"),
        ("examples/fictional_continent", "0xb1a464a88c0645b6"),
        ("prototype", "0x3586c1c8eed151c5"),
        ("japan_regions", "0x84496a68bf4c1941"),
    ] {
        let w = World::load_from_dir(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!(crate::format_hash(w.data_hash()), hash, "{path}");
        assert!(!w.projects().is_present());
    }
}

// ---- 9. ロードの誤り ----

#[test]
fn load_errors_are_reported_together() {
    let e = load_err(
        r#"{ "groups": [ { "id": "g", "slots": "realm.exists" }, { "id": "g", "slots": 1 }, { "id": "Bad", "slots": 1 } ],
             "projects": [
               { "id": "a", "group": "nope", "work": 0, "refund_permille": 1001 },
               { "id": "a", "group": "g", "work": 1, "cost": -1 },
               { "id": "b", "group": "g", "work": 1, "available": "state.factories > 0", "speed": "province.is_land" },
               { "id": "c", "group": "g", "target_type": "province", "work": 1, "available": "state.factories > 0",
                 "on_complete": [ { "effect": "set_variable", "variable": "realm.a", "value": "other.a" } ] },
               { "id": "d", "group": "g", "work": 1, "cost": { "nope": 1 }, "ai_weight": "realm.exists",
                 "ai_weight_by_profile": { "nope": "1" },
                 "on_cancel": [ { "effect": "call", "name": "nope" } ] },
               { "id": "e", "group": "g", "work": 1, "visible": "realm.project_done_count.nope > 0" } ] }"#,
    );
    for needle in [
        "group `g`.slots",
        "`Bad` は英小文字",
        "グループ `nope`",
        "work は 0 より大きい",
        "refund_permille は 0〜1000",
        "project `b`.available",
        "project `b`.speed",
        "project `c`.available",
        "project `c`.on_complete",
        "project `d`.on_cancel",
        "project `e`.visible",
    ] {
        assert!(e.contains(needle), "`{needle}` がない:\n{e}");
    }
    assert!(e.lines().filter(|l| l.contains("project `d`")).count() >= 4, "{e}");
    assert!(e.lines().filter(|l| l.contains("project `a`")).count() >= 4, "{e}");
}

#[test]
fn unknown_fields_and_types_are_rejected() {
    for bad in [
        r#"{ "groups": [ { "id": "g", "slots": 1, "extra": 1 } ] }"#,
        r#"{ "groups": [ { "id": "g" } ] }"#,
        r#"{ "groups": [ { "id": "g", "slots": 1 } ], "projects": [ { "id": "a", "group": "g" } ] }"#,
        r#"{ "groups": [ { "id": "g", "slots": 1 } ], "projects": [ { "id": "a", "group": "g", "work": 1, "target_type": "sea" } ] }"#,
        r#"{ "groups": [ { "id": "g", "slots": 1 } ], "projects": [ { "id": "a", "group": "g", "work": 1, "target": "state" } ] }"#,
    ] {
        assert!(World::load_from_dir(dir(Some(bad), None)).is_err(), "{bad}");
    }
}

#[test]
fn shared_effects_can_be_called_and_counts_can_be_used_from_other_files() {
    let p = projects(r#"{ "id": "x", "group": "g", "target_type": "state", "work": 1,
        "on_complete": [ { "effect": "call", "name": "build" } ] }"#);
    let events = r#"{ "scripted_effects": { "build": [
          { "effect": "set_variable", "variable": "realm.a", "value": "realm.a + 1" } ] },
        "decisions": [ { "id": "after", "name": "after", "available": "realm.project_done_count.x >= 1", "effects": [] } ] }"#;
    let mut w = load_with(&p, Some(events));
    let k = w.scripted().decisions.iter().position(|d| d.id == "after").unwrap();
    assert!(w.decision_check(AAA, k).is_err());
    start(&mut w, AAA, "x", state(1)).unwrap();
    days(&mut w, 1);
    assert_eq!(realm_var(&w, "realm.a", AAA), Fixed::ONE);
    assert!(w.decision_check(AAA, k).is_ok());
}

// ---- 道具 ----

#[test]
fn console_lines_start_cancel_and_list_projects() {
    let mut w = load(FACTORY);
    let sim = |w: &World, line: &str| match parse_console_line(w, line) {
        Ok(ConsoleAction::Sim(c)) => c,
        r => panic!("{line}: {r:?}"),
    };
    assert_eq!(parse_console_line(&w, "projects"), Ok(ConsoleAction::Query(Query::Projects(None))));
    assert_eq!(parse_console_line(&w, "projects bbb"), Ok(ConsoleAction::Query(Query::Projects(Some(BBB)))));
    let c = sim(&w, "start_project AAA build_factory 1");
    assert_eq!(c, SimCommand::StartProject { realm: AAA, project: "build_factory".into(), target: state(1) });
    apply(&mut w, c);
    let c = sim(&w, "start_project AAA metal");
    apply(&mut w, c);
    for bad in ["start_project AAA build_factory", "start_project AAA build_factory 99", "start_project AAA metal 1", "start_project"] {
        assert!(parse_console_line(&w, bad).is_err(), "{bad}");
    }
    assert!(matches!(
        parse_console_line(&w, "start_project AAA build_factory 99"),
        Err(ParseError::UnknownState(StateId(99)))
    ));
    // 無い id はコマンドの適用でエラーになる。
    let c = sim(&w, "start_project AAA nope 3");
    assert!(matches!(w.apply_command(c), Err(CommandError::UnknownProject(_))));

    let lines = w.project_lines(Some(AAA)).join("\n");
    for needle in ["construction: 進行中 1 / 枠 2", "build_factory (ステート 1 S1)", "あと 3 日", "metal", "steel"] {
        assert!(lines.contains(needle), "`{needle}` がない:\n{lines}");
    }
    assert!(w.project_lines(None).join("\n").contains("CCC"));
    let c = sim(&w, "cancel_project AAA build_factory 1");
    apply(&mut w, c);
    assert_eq!(w.active_projects(AAA).count(), 1);
    let none = World::load_from_dir(dir(None, None)).unwrap();
    assert_eq!(none.project_lines(None).len(), 1);
}

#[test]
fn speed_reports_the_stats_it_reads_with_their_holders() {
    let d = dir(
        Some(&projects(
            r#"{ "id": "works", "group": "g", "target_type": "state", "work": 10,
                 "speed": "state.stat.build * realm.stat.industry * if(realm.war_count > 0, 1, realm.stat.industry) + state.owner.stat.industry" },
               { "id": "owner", "group": "g", "target_type": "state", "work": 10, "speed": "state.owner.stat.industry" },
               { "id": "duel", "group": "g", "target_type": "realm", "work": 10, "speed": "realm.stat.industry - other.stat.industry + 1" },
               { "id": "sums", "group": "g", "work": 10, "speed": "sum(states, state.stat.build)" },
               { "id": "fixed", "group": "g", "work": 10, "speed": 2 }"#,
        )),
        None,
    );
    std::fs::write(
        d.join("data/modifiers.json"),
        r#"{ "stats": [ { "id": "build", "scope": "state", "side": "owner", "base": 2 },
                        { "id": "industry", "scope": "realm", "base": 3 } ], "modifiers": [] }"#,
    )
    .unwrap();
    let w = World::load_from_dir(&d).unwrap_or_else(|e| panic!("{e}"));
    let hash = w.state_hash();
    let id = |s: &str| w.modifiers().stat_index(s).unwrap();
    let of = |p: &str, t| w.project_speed_stats(AAA, w.projects().index(p).unwrap(), t);
    // 同じ実体の同じ数値は 1 度だけ。
    assert_eq!(of("works", state(1)), [(id("build"), ScopeKey::State(StateId(1))), (id("industry"), ScopeKey::Realm(AAA))]);
    assert_eq!(
        of("duel", ProjectTarget::Realm(BBB)),
        [(id("industry"), ScopeKey::Realm(AAA)), (id("industry"), ScopeKey::Realm(BBB))]
    );
    // 持ち主は式のとおりに引く (始める陣営ではない)。
    assert_eq!(of("owner", state(2)), [(id("industry"), ScopeKey::Realm(BBB))]);
    assert!(of("sums", NONE).is_empty() && of("fixed", NONE).is_empty());
    assert!(w.project_speed_stats(AAA, 99, NONE).is_empty());
    assert_eq!(w.state_hash(), hash);
}
