//! M7c-1 (県・ステート・相手国への効果、対象の選び方、`root`・`other`、`SimCommand` を呼ぶ効果、
//! `on_peace`) の単体テスト。`units_tests.rs` の帯状マップに勝利点を足して使う。
//!
//! ```text
//! P1 P2 P3 | P4 P5 P6 | P7 | P8   (AAA | BBB | CCC | DDD)、P9 は海、P10 は通れない (S2)
//! 勝利点: P1=1、P4=5、P7=5、P8=2 (S1=1、S2=5、S3=5、S4=2)
//! ```

use crate::command::SimCommand;
use crate::fixed::Fixed;
use crate::replay::{ReplayLog, ReplayRecorder};
use crate::script::{ScopeKey, Value};
use crate::test_support::{assert_save_load_trajectory_eq, TempDir};
use crate::types::{CommandError, LoadError, ProvinceId, RealmId, StateId, WorldEvent};
use crate::units::tests::{apply, write_strip, AAA, BBB};
use crate::world::World;

const CCC: RealmId = RealmId(3);
const DDD: RealmId = RealmId(4);
const DAY: u64 = 24;

const SCENARIO: &str = r#"{ "rules": { "unit_speed": 500, "initial_stockpile": 50, "recruit_cost": 10,
    "base_daily_income": 0, "province_daily_income": 0, "truce_days": 30 },
  "ai_profiles": { "default": { "declare_war": false, "recruit": false } } }"#;

const PROVINCES: &str = r#"{"sea_rgb":[0,0,255],"provinces":[
    {"id":1,"name":"P1","rgb":[1,1,1],"state_id":1,"victory_points":1},
    {"id":2,"name":"P2","rgb":[2,2,2],"state_id":1},
    {"id":3,"name":"P3","rgb":[3,3,3],"state_id":1},
    {"id":4,"name":"P4","rgb":[4,4,4],"state_id":2,"victory_points":5},
    {"id":5,"name":"P5","rgb":[5,5,5],"state_id":2},
    {"id":6,"name":"P6","rgb":[6,6,6],"state_id":2},
    {"id":7,"name":"P7","rgb":[7,7,7],"state_id":3,"victory_points":5},
    {"id":8,"name":"P8","rgb":[8,8,8],"state_id":4,"victory_points":2},
    {"id":9,"name":"Sea","rgb":[9,9,9],"kind":"sea"},
    {"id":10,"name":"Alps","rgb":[10,10,10],"kind":"impassable","state_id":2}]}"#;

const VARS: &str = r#"{ "variables": [
    { "name": "province.population", "type": "fixed", "default": 100 },
    { "name": "state.factories", "type": "fixed" },
    { "name": "realm.last_peace_with", "type": "realm" },
    { "name": "global.counter", "type": "fixed" } ] }"#;

fn dir_with(events: &str) -> TempDir {
    let dir = write_strip(Some(SCENARIO), None);
    std::fs::write(dir.join("data/provinces.json"), PROVINCES).unwrap();
    std::fs::write(dir.join("data/variables.json"), VARS).unwrap();
    std::fs::write(dir.join("data/events.json"), events).unwrap();
    dir
}

/// 外交 (`rules.diplomacy`) のあるシナリオ。
fn load_with_diplomacy(events: &str) -> World {
    let dir = dir_with(events);
    let scenario = SCENARIO.replace(
        r#""truce_days": 30"#,
        r#""truce_days": 30, "diplomacy": { "coalition_threshold": 0.3, "coalition_dissolve_ratio": 0.2 }"#,
    );
    std::fs::write(dir.join("data/scenario.json"), scenario).unwrap();
    World::load_from_dir(dir).unwrap_or_else(|e| panic!("{e}"))
}

fn load(events: &str) -> World {
    World::load_from_dir(dir_with(events)).unwrap_or_else(|e| panic!("{e}"))
}

fn load_err(events: &str) -> String {
    match World::load_from_dir(dir_with(events)) {
        Err(LoadError::Script { errors, .. }) => errors.join("\n"),
        Err(e) => panic!("想定外のエラー: {e}"),
        Ok(_) => panic!("ロードに成功してしまった"),
    }
}

/// 決定 1 つ (`id`、効果の JSON) だけの `events.json`。
fn decision(id: &str, effects: &str) -> String {
    format!(
        r#"{{ "decisions": [ {{ "id": "{id}", "name": "{id}", "effects": [ {effects} ] }} ] }}"#
    )
}

fn decide(w: &mut World, realm: RealmId, id: &str) -> Result<Vec<WorldEvent>, CommandError> {
    w.apply_command(SimCommand::ExecuteDecision {
        realm,
        decision: id.to_string(),
    })
    .map(|r| r.events)
}

fn steps(w: &mut World, n: u64) -> Vec<WorldEvent> {
    let mut out = Vec::new();
    for _ in 0..n {
        out.extend(w.step());
    }
    out
}

fn var(w: &World, name: &str, key: ScopeKey) -> Value {
    let i = w.script().variable_index(name).unwrap();
    w.variable_value(i, key).unwrap()
}

fn population(w: &World, id: u16) -> Fixed {
    match var(w, "province.population", ScopeKey::Province(ProvinceId(id))) {
        Value::Fixed(v) => v,
        v => panic!("{v:?}"),
    }
}

fn factories(w: &World, id: u16) -> Fixed {
    match var(w, "state.factories", ScopeKey::State(StateId(id))) {
        Value::Fixed(v) => v,
        v => panic!("{v:?}"),
    }
}

fn counter(w: &World) -> Fixed {
    match var(w, "global.counter", ScopeKey::Global) {
        Value::Fixed(v) => v,
        v => panic!("{v:?}"),
    }
}

fn f(n: i64) -> Fixed {
    Fixed::from_int(n)
}

fn failures(events: &[WorldEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            WorldEvent::ScriptEffectFailed { reason, .. } => Some(reason.clone()),
            _ => None,
        })
        .collect()
}

// ---- 完了の目安 1: 県の人口を毎月増やす ----

const MONTHLY_GROWTH: &str = r#"{ "on_actions": { "on_monthly": [
    { "effect": "every", "over": "provinces", "limit": "province.owner == realm and province.is_land",
      "effects": [ { "effect": "set_variable", "variable": "province.population",
                     "value": "province.population + 1" } ] } ] } }"#;

#[test]
fn monthly_every_province_grows_population_of_own_land_only() {
    let mut w = load(MONTHLY_GROWTH);
    assert_eq!(population(&w, 1), f(100));
    // 次の月初まで進める (開始日は 1 日なので、2 回目の月初の日次処理まで)。
    let mut months = 0;
    while months < 2 {
        for e in w.step() {
            if matches!(e, WorldEvent::MonthChanged { .. }) {
                months += 1;
            }
        }
    }
    for id in 1..=8 {
        assert_eq!(population(&w, id), f(102), "P{id}");
    }
    // 海と通れない土地は陸ではないので増えない。
    assert_eq!(population(&w, 9), f(100));
    assert_eq!(population(&w, 10), f(100));
}

#[test]
fn decision_every_province_touches_only_the_actors_provinces() {
    let events = decision(
        "grow",
        r#"{ "effect": "every", "over": "provinces", "limit": "province.owner == realm",
             "effects": [ { "effect": "set_variable", "variable": "province.population",
                            "value": "province.population * 2" } ] }"#,
    );
    let mut w = load(&events);
    decide(&mut w, BBB, "grow").unwrap();
    for id in [4, 5, 6, 10] {
        assert_eq!(population(&w, id), f(200), "P{id}");
    }
    for id in [1, 2, 3, 7, 8, 9] {
        assert_eq!(population(&w, id), f(100), "P{id}");
    }
    // 既定値と同じ値は持たない (書いた県だけが変数ストアに入る)。
    assert_eq!(w.variables().len(), 4);
}

// ---- 完了の目安 2: 相手国に資源を渡す ----

#[test]
fn with_realm_gives_resources_to_another_realm() {
    let events = decision(
        "gift",
        r#"{ "effect": "add_resource", "amount": "-10" },
           { "effect": "with", "realm": "@BBB",
             "effects": [ { "effect": "add_resource", "amount": "10" } ] }"#,
    );
    let mut w = load(&events);
    decide(&mut w, AAA, "gift").unwrap();
    assert_eq!(w.stockpile(AAA), f(40));
    assert_eq!(w.stockpile(BBB), f(60));
    assert_eq!(w.stockpile(CCC), f(50));
}

#[test]
fn best_realm_picks_the_poorest_other_realm_and_root_stays_the_actor() {
    // root は with・best・集計の中でも決定を実行した陣営を指す。
    let events = decision(
        "aid",
        r#"{ "effect": "best", "over": "realms", "limit": "realm != root and not realm.eliminated",
             "score": "-realm.resource.main",
             "effects": [ { "effect": "add_resource", "amount": "root.resource.main / 10" } ] },
           { "effect": "set_variable", "variable": "global.counter",
             "value": "count(realms, realm != root and realm.resource.main > 50)" }"#,
    );
    let mut w = load(&events);
    // BBB と DDD が最も貧しい (同点) → ID が最小の BBB だけが受け取る。
    w.add_stockpile_of(BBB, crate::catalog::ResourceId(0), f(-20));
    w.add_stockpile_of(DDD, crate::catalog::ResourceId(0), f(-20));
    w.add_stockpile_of(AAA, crate::catalog::ResourceId(0), f(30));
    decide(&mut w, AAA, "aid").unwrap();
    assert_eq!(w.stockpile(BBB), f(38));
    assert_eq!(w.stockpile(DDD), f(30));
    assert_eq!(w.stockpile(AAA), f(80));
    // AAA を除いて 50 を超えるのは無し (CCC は 50 ちょうど)。
    assert_eq!(counter(&w), f(0));
}

// ---- 完了の目安 3: VP が最大のステートを選ぶ ----

#[test]
fn best_state_by_victory_points_breaks_ties_by_lowest_id() {
    let events = decision(
        "build",
        r#"{ "effect": "best", "over": "states", "score": "state.victory_points",
             "effects": [ { "effect": "set_variable", "variable": "state.factories",
                            "value": "state.factories + 1" } ] }"#,
    );
    let mut w = load(&events);
    assert_eq!(
        w.eval_expr(
            "state.victory_points",
            crate::script::Bindings {
                state: Some(StateId(2)),
                ..Default::default()
            }
        ),
        Ok(Value::Fixed(f(5)))
    );
    decide(&mut w, AAA, "build").unwrap();
    // S2 と S3 が 5 で同点 → ID の小さい S2。
    assert_eq!(factories(&w, 2), f(1));
    assert_eq!(factories(&w, 3), f(0));
    assert_eq!(factories(&w, 1), f(0));
}

#[test]
fn best_own_state_by_victory_points() {
    let events = decision(
        "build",
        r#"{ "effect": "best", "over": "states", "limit": "state.owner == realm",
             "score": "state.victory_points",
             "effects": [ { "effect": "set_variable", "variable": "state.factories",
                            "value": "state.factories + 1" } ] }"#,
    );
    let mut w = load(&events);
    apply(
        &mut w,
        SimCommand::SetOwner {
            state: StateId(3),
            realm: AAA,
        },
    );
    decide(&mut w, AAA, "build").unwrap();
    assert_eq!(factories(&w, 3), f(1));
    assert_eq!(factories(&w, 1), f(0));
    assert_eq!(factories(&w, 2), f(0));
    // 条件に合うものが無ければ何もしない (失敗ではない)。CCC は S3 を失ってステートが無い。
    let ev = decide(&mut w, CCC, "build").unwrap();
    assert!(failures(&ev).is_empty(), "{ev:?}");
    assert_eq!(factories(&w, 3), f(1));
}

// ---- 対象は先に決まる ----

#[test]
fn every_decides_targets_before_running_effects() {
    let events = decision(
        "tick",
        r#"{ "effect": "every", "over": "provinces", "limit": "global.counter < 3",
             "effects": [ { "effect": "set_variable", "variable": "global.counter",
                            "value": "global.counter + 1" } ] }"#,
    );
    let mut w = load(&events);
    decide(&mut w, AAA, "tick").unwrap();
    // 実行中に条件が偽になっても、先に決めた 10 県すべてに効果が掛かる。
    assert_eq!(counter(&w), f(10));
}

#[test]
fn with_province_and_state_bind_for_inner_effects() {
    let events = decision(
        "mark",
        r#"{ "effect": "best", "over": "provinces", "limit": "province.owner == realm",
             "score": "province.victory_points",
             "effects": [ { "effect": "with", "state": "province.state", "effects": [
               { "effect": "set_variable", "variable": "province.population", "value": "7" },
               { "effect": "set_variable", "variable": "state.factories", "value": "3" } ] } ] },
           { "effect": "with", "province": "realm.capital", "effects": [
               { "effect": "set_variable", "variable": "province.population", "value": "9" } ] }"#,
    );
    let mut w = load(&events);
    // この帯状マップには首都の仕組みが無いので realm.capital は none。
    assert_eq!(
        w.eval_expr("realm.capital", crate::script::Bindings::realm(BBB)),
        Ok(Value::Province(ProvinceId(0)))
    );
    let ev = decide(&mut w, BBB, "mark").unwrap();
    // P4 (VP 5) とそのステート S2 に書く。none の県を指す with だけが失敗する。
    assert_eq!(population(&w, 4), f(7));
    assert_eq!(factories(&w, 2), f(3));
    assert_eq!(failures(&ev).len(), 1, "{ev:?}");
    assert_eq!(population(&w, 5), f(100));
}

#[test]
fn with_none_realm_fails_only_that_effect() {
    let events = decision(
        "orphan",
        r#"{ "effect": "with", "realm": "realm.parent",
             "effects": [ { "effect": "add_resource", "amount": "5" } ] },
           { "effect": "add_resource", "amount": "1" }"#,
    );
    let mut w = load(&events);
    let ev = decide(&mut w, AAA, "orphan").unwrap();
    assert_eq!(failures(&ev).len(), 1, "{ev:?}");
    assert_eq!(w.stockpile(AAA), f(51));
}

// ---- 入れ子の束縛と `this` ----

/// `this` は束縛のうち最も具体的なもの (province → state → realm) で、入れ子の内側で `realm` や `state` を
/// 束縛し直しても、県が束縛されている間は県のまま。明示名 (`realm`・`province`・`state`) は直近の束縛を指す。
#[test]
fn this_keeps_the_most_specific_binding_in_nested_scopes() {
    // `this` の中身を数で残す: 期待どおりなら `ok`、違えば 0 にする。
    let mark = |variable: &str, want: &str, ok: &str| {
        format!(
            r#"{{ "effect": "set_variable", "variable": "{variable}", "value": "if({want}, {ok}, 0)" }}"#
        )
    };

    // 県 → 陣営: `this` は外側の県、`realm` は内側の陣営。`limit` と集計の中でも同じ。
    let province_then_realms = format!(
        r#"{{ "effect": "every", "over": "provinces", "limit": "province.owner == realm and province.victory_points == 5",
             "effects": [ {{ "effect": "every", "over": "realms", "limit": "realm != root and this == province",
               "effects": [ {},
                 {{ "effect": "set_variable", "variable": "realm.last_peace_with", "value": "root" }} ] }} ] }}"#,
        mark(
            "province.population",
            "this == province and realm != root and count(realms, this == province) == 4",
            "province.population + 1"
        )
    );
    let mut w = load(&decision("nest", &province_then_realms));
    let ev = decide(&mut w, BBB, "nest").unwrap();
    assert!(failures(&ev).is_empty(), "{ev:?}");
    assert_eq!(population(&w, 4), f(103), "BBB 以外の 3 陣営について 1 回ずつ");
    for (realm, peer) in [(AAA, BBB), (BBB, RealmId(0)), (CCC, BBB), (DDD, BBB)] {
        assert_eq!(last_peace(&w, realm), Value::Realm(peer), "`realm` は内側の陣営");
    }

    // 県 → `with realm` / `with state`: `this` は県のまま。
    let province_then_with = format!(
        r#"{{ "effect": "best", "over": "provinces", "limit": "province.owner == realm", "score": "province.victory_points",
             "effects": [
               {{ "effect": "with", "realm": "@CCC", "effects": [ {} ] }},
               {{ "effect": "with", "state": "province.state", "effects": [ {} ] }} ] }}"#,
        mark("province.population", "this == province and realm == @CCC", "7"),
        mark("state.factories", "this == province and state == province.state", "3"),
    );
    let mut w = load(&decision("with", &province_then_with));
    let ev = decide(&mut w, BBB, "with").unwrap();
    assert!(failures(&ev).is_empty(), "{ev:?}");
    assert_eq!((population(&w, 4), factories(&w, 2)), (f(7), f(3)));

    // 陣営 → ステート → 県: 具体的なものを束縛するたびに `this` が移る。
    let realm_state_province = format!(
        r#"{{ "effect": "with", "realm": "@BBB", "effects": [
               {{ "effect": "if", "limit": "this == realm and this != root", "then": [ {} ] }},
               {{ "effect": "every", "over": "states", "limit": "this == state and state.owner == realm", "effects": [ {},
                 {{ "effect": "every", "over": "provinces", "limit": "this == province and province.state == state and province.is_land",
                   "effects": [ {} ] }} ] }} ] }}"#,
        mark("global.counter", "this == @BBB", "1"),
        mark("state.factories", "this == state", "2"),
        mark("province.population", "this == province", "5"),
    );
    let mut w = load(&decision("down", &realm_state_province));
    let ev = decide(&mut w, AAA, "down").unwrap();
    assert!(failures(&ev).is_empty(), "{ev:?}");
    assert_eq!((counter(&w), factories(&w, 2)), (f(1), f(2)));
    assert_eq!([4, 5, 6, 7].map(|p| population(&w, p)), [f(5), f(5), f(5), f(100)]);
}

/// 入れ子の内側の `this` の型はロード時に決まる。内側の陣営の値を `this` で読もうとするとロードエラーになり、
/// 明示名で書けば読める。
#[test]
fn realm_fields_through_this_inside_a_province_scope_are_load_errors() {
    let nested = |value: &str| {
        decision(
            "nest",
            &format!(
                r#"{{ "effect": "every", "over": "provinces", "limit": "province.victory_points == 1",
                     "effects": [ {{ "effect": "with", "realm": "@BBB", "effects": [
                       {{ "effect": "set_variable", "variable": "global.counter", "value": "{value}" }} ] }} ] }}"#
            ),
        )
    };
    let err = load_err(&nested("this.land_count"));
    assert!(err.contains("land_count"), "{err}");
    let mut w = load(&nested("realm.land_count * 10 + this.victory_points"));
    decide(&mut w, AAA, "nest").unwrap();
    assert_eq!(counter(&w), f(31), "BBB の陸 3 県 × 10 + P1 の勝利点 1");
}

/// `scripted_effects` の中の `this` は、どこから `call` しても呼び出したときの `realm`。呼び出し側の県・ステート・
/// `other` は中へ渡らず、呼び出しから戻ると元の束縛に戻る。
#[test]
fn this_in_scripted_effects_is_the_calling_realm_from_any_scope() {
    let events = r#"{
      "scripted_effects": {
        "tally": [ { "effect": "set_variable", "variable": "global.counter",
                     "value": "global.counter + if(this == realm, this.land_count, 1000)" } ],
        "outer": [ { "effect": "call", "name": "tally" } ],
        "own_scope": [ { "effect": "best", "over": "provinces", "limit": "province.owner == realm", "score": "province.victory_points",
                         "effects": [ { "effect": "set_variable", "variable": "province.population",
                                        "value": "if(this == province, 7, 0)" } ] } ]
      },
      "decisions": [
        { "id": "top", "name": "top", "effects": [ { "effect": "call", "name": "tally" } ] },
        { "id": "province", "name": "province", "effects": [
          { "effect": "every", "over": "provinces", "limit": "province.owner == realm and province.is_land",
            "effects": [ { "effect": "call", "name": "outer" },
                         { "effect": "set_variable", "variable": "province.population", "value": "if(this == province, 5, 0)" } ] } ] },
        { "id": "state", "name": "state", "effects": [
          { "effect": "every", "over": "states", "limit": "state.owner == realm",
            "effects": [ { "effect": "call", "name": "tally" } ] } ] },
        { "id": "realm", "name": "realm", "effects": [
          { "effect": "best", "over": "provinces", "score": "province.victory_points", "effects": [
            { "effect": "with", "realm": "@CCC", "effects": [ { "effect": "call", "name": "tally" } ] } ] } ] },
        { "id": "own_scope", "name": "own_scope", "effects": [
          { "effect": "best", "over": "provinces", "score": "-province.victory_points", "effects": [ { "effect": "call", "name": "own_scope" } ] } ] }
      ],
      "on_actions": { "on_province_controller_changed": [
        { "effect": "if", "limit": "province.controller == realm", "then": [ { "effect": "call", "name": "tally" } ] } ] }
    }"#;
    // 陸は AAA・BBB が 3 県ずつ、CCC が 1 県。
    for (id, realm, want) in [("top", AAA, 3), ("province", BBB, 9), ("state", BBB, 3)] {
        let mut w = load(events);
        let ev = decide(&mut w, realm, id).unwrap();
        assert!(failures(&ev).is_empty(), "{id}: {ev:?}");
        assert_eq!(counter(&w), f(want), "{id}");
        if id == "province" {
            assert_eq!([4, 5, 6].map(|p| population(&w, p)), [f(5); 3], "戻った後の `this` は県");
        }
    }
    // 県の中で `realm` を束縛し直してから呼ぶと、その陣営になる。
    let mut w = load(events);
    let ev = decide(&mut w, AAA, "realm").unwrap();
    assert_eq!((failures(&ev).len(), counter(&w)), (0, f(1)), "CCC の陸 1 県");
    // 中で束縛した県は、ふだんどおり `this` になる。
    let mut w = load(events);
    let ev = decide(&mut w, BBB, "own_scope").unwrap();
    assert!(failures(&ev).is_empty(), "{ev:?}");
    assert_eq!(population(&w, 4), f(7));
    // 州を束縛する `on_actions` から呼んでも同じ (AAA が P4 を占領して 4 県)。
    let mut w = load(events);
    apply(&mut w, SimCommand::DeclareWar { a: AAA, b: BBB });
    let ev = apply(&mut w, SimCommand::SetController { province: ProvinceId(4), realm: AAA });
    assert!(failures(&ev).is_empty(), "{ev:?}");
    assert_eq!(counter(&w), f(4));
}

// ---- 静的検証 ----

#[test]
fn static_validation_of_new_effects() {
    let cases: &[(&str, &str)] = &[
        (
            r#"{ "effect": "set_variable", "variable": "province.population", "value": "1" }"#,
            "province が束縛されていません",
        ),
        (r#"{ "effect": "with", "effects": [] }"#, "どれか 1 つ以上"),
        (
            r#"{ "effect": "add_resource", "amount": "other.resource.main" }"#,
            "`other` は on_war_declared と on_peace",
        ),
        (
            r#"{ "effect": "best", "over": "states", "score": "state.owner", "effects": [] }"#,
            "fixed 型の式が要ります",
        ),
        (
            r#"{ "effect": "every", "over": "units", "effects": [] }"#,
            "unknown variant",
        ),
        (
            r#"{ "effect": "set_state_owner" }"#,
            "state を省略できるのは",
        ),
        (
            r#"{ "effect": "set_province_controller" }"#,
            "province を省略できるのは",
        ),
        (
            r#"{ "effect": "every", "over": "states", "effects": [
                 { "effect": "set_variable", "variable": "province.population", "value": "1" } ] }"#,
            "province が束縛されていません",
        ),
    ];
    for (effect, want) in cases {
        let events = decision("x", effect);
        let msg = match World::load_from_dir(dir_with(&events)) {
            Err(LoadError::Script { errors, .. }) => errors.join("\n"),
            Err(e) => e.to_string(),
            Ok(_) => panic!("ロードに成功してしまった: {effect}"),
        };
        assert!(msg.contains(want), "{effect}\n→ {msg}");
    }
    // 束縛していれば通る。
    load(&decision(
        "ok",
        r#"{ "effect": "every", "over": "states", "effects": [
             { "effect": "set_state_owner" },
             { "effect": "with", "province": "realm.capital", "effects": [
               { "effect": "set_province_controller", "controller": "root" } ] } ] }"#,
    ));
    // `other` は on_war_declared と on_peace の中なら使える。
    load(
        r#"{ "on_actions": {
        "on_war_declared": [ { "effect": "set_variable", "variable": "realm.last_peace_with", "value": "other" } ],
        "on_peace": [ { "effect": "with", "realm": "other", "effects": [] } ] } }"#,
    );
    let msg = load_err(
        r#"{ "on_actions": {
        "on_monthly": [ { "effect": "set_variable", "variable": "realm.last_peace_with", "value": "other" } ] } }"#,
    );
    assert!(msg.contains("`other`"), "{msg}");
}

#[test]
fn new_fields_do_not_change_data_hash_of_existing_events() {
    // 新しい欄 (`on_peace` など) は空なら正規の並びに書かない。
    let a = load(&decision(
        "a",
        r#"{ "effect": "add_resource", "amount": "1" }"#,
    ));
    let b = load(
        &decision("a", r#"{ "effect": "add_resource", "amount": "1" }"#).replace(
            r#""decisions""#,
            r#""on_actions": { "on_peace": [] }, "decisions""#,
        ),
    );
    assert_eq!(a.data_hash(), b.data_hash());
}

// ---- SimCommand を呼ぶ効果 ----

#[test]
fn command_effects_match_sim_commands() {
    let events = decision(
        "take",
        r#"{ "effect": "every", "over": "states", "limit": "state.owner == @BBB",
             "effects": [ { "effect": "set_state_owner" } ] },
           { "effect": "annex", "target": "@DDD" }"#,
    );
    let mut a = load(&events);
    let mut b = a.clone();
    decide(&mut a, AAA, "take").unwrap();
    apply(
        &mut b,
        SimCommand::SetOwner {
            state: StateId(2),
            realm: AAA,
        },
    );
    apply(
        &mut b,
        SimCommand::Annex {
            target: DDD,
            by: AAA,
        },
    );
    // 決定の実行の記録 (`decision_uses`) を除けば同じ状態。
    b.decision_uses = a.decision_uses.clone();
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(a.state(StateId(2)).unwrap().owner, AAA);
}

#[test]
fn rejected_command_effect_only_reports_a_failure() {
    let events = decision(
        "odd",
        r#"{ "effect": "set_parent", "parent": "realm" },
           { "effect": "form_alliance", "target": "@BBB" },
           { "effect": "add_resource", "amount": "1" }"#,
    );
    let mut w = load(&events);
    let before = w.clone();
    let ev = decide(&mut w, AAA, "odd").unwrap();
    // 自己参照の宗主と、外交の無いシナリオの同盟は拒否される。残りの効果は続く。
    assert_eq!(failures(&ev).len(), 2, "{ev:?}");
    assert_eq!(w.stockpile(AAA), f(51));
    assert_eq!(
        w.realm(AAA).unwrap().parent,
        before.realm(AAA).unwrap().parent
    );
}

#[test]
fn set_parent_none_makes_independent() {
    let events = decision("free", r#"{ "effect": "set_parent", "parent": "none" }"#);
    let mut w = load(&events);
    apply(
        &mut w,
        SimCommand::SetParent {
            realm: CCC,
            parent: Some(AAA),
        },
    );
    // 宗主のいる陣営は決定を実行できないので、宗主側の効果から with で回す。
    let events2 = decision(
        "release",
        r#"{ "effect": "with", "realm": "@CCC", "effects": [ { "effect": "set_parent", "parent": "none" } ] }"#,
    );
    let mut w2 = load(&events2);
    apply(
        &mut w2,
        SimCommand::SetParent {
            realm: CCC,
            parent: Some(AAA),
        },
    );
    decide(&mut w2, AAA, "release").unwrap();
    assert_eq!(w2.realm(CCC).unwrap().parent, None);
    assert!(decide(&mut w, CCC, "free").is_err());
}

/// 外交の効果が、`SimCommand` を直接適用したときと同じ状態と出来事になる。
#[test]
fn diplomacy_command_effects_match_sim_commands() {
    let form = SimCommand::FormAlliance { a: CCC, b: DDD };
    let war = SimCommand::DeclareWar { a: CCC, b: DDD };
    // AAA の支配率は 3/8、CCC は 1/8 なので、CCC は AAA への包囲網に加われる。
    let join = SimCommand::JoinCoalition {
        realm: CCC,
        target: AAA,
    };
    let cases: Vec<(&str, Option<SimCommand>, SimCommand)> = vec![
        (
            r#"{ "effect": "form_alliance", "target": "@DDD" }"#,
            None,
            form.clone(),
        ),
        (
            r#"{ "effect": "propose_alliance", "target": "@DDD" }"#,
            None,
            SimCommand::ProposeAlliance { from: CCC, to: DDD },
        ),
        (
            r#"{ "effect": "break_alliance", "target": "@DDD" }"#,
            Some(form),
            SimCommand::BreakAlliance { a: CCC, b: DDD },
        ),
        (
            r#"{ "effect": "join_coalition", "target": "@AAA" }"#,
            None,
            join.clone(),
        ),
        (
            r#"{ "effect": "leave_coalition", "target": "@AAA" }"#,
            Some(join),
            SimCommand::LeaveCoalition {
                realm: CCC,
                target: AAA,
            },
        ),
        (
            r#"{ "effect": "propose_peace", "target": "@DDD", "terms": "cede_occupied" }"#,
            Some(war),
            SimCommand::ProposePeace {
                from: CCC,
                to: DDD,
                terms: crate::cession::PeaceTerms::CedeOccupied,
            },
        ),
    ];
    for (effect, setup, cmd) in cases {
        let mut a = load_with_diplomacy(&decision("act", effect));
        if let Some(setup) = setup {
            apply(&mut a, setup);
        }
        let mut b = a.clone();
        let before = a.state_hash();
        let ev_a = decide(&mut a, CCC, "act").unwrap();
        let ev_b = apply(&mut b, cmd);
        assert_ne!(b.state_hash(), before, "{effect}: 状態が変わるはず");
        // 先頭は DecisionTaken。
        assert_eq!(ev_a[1..], ev_b[..], "{effect}");
        b.decision_uses = a.decision_uses.clone();
        assert_eq!(a.state_hash(), b.state_hash(), "{effect}");
    }
}

// ---- on_peace ----

const PEACE: &str = r#"{ "on_actions": { "on_peace": [
    { "effect": "set_variable", "variable": "realm.last_peace_with", "value": "other" },
    { "effect": "set_variable", "variable": "global.counter", "value": "global.counter + 1" } ] } }"#;

fn last_peace(w: &World, r: RealmId) -> Value {
    var(w, "realm.last_peace_with", ScopeKey::Realm(r))
}

#[test]
fn on_peace_runs_once_per_side_with_other_bound() {
    let mut w = load(PEACE);
    apply(&mut w, SimCommand::DeclareWar { a: AAA, b: BBB });
    let ev = apply(
        &mut w,
        SimCommand::MakePeace {
            a: BBB,
            b: AAA,
            terms: Default::default(),
        },
    );
    let concluded: Vec<_> = ev
        .iter()
        .filter(|e| matches!(e, WorldEvent::PeaceConcluded { .. }))
        .collect();
    assert_eq!(
        concluded,
        vec![&WorldEvent::PeaceConcluded {
            a: AAA,
            b: BBB,
            terms: Default::default()
        }]
    );
    // PeaceConcluded は WarEnded より後。
    let ended = ev
        .iter()
        .position(|e| matches!(e, WorldEvent::WarEnded { .. }))
        .unwrap();
    let pc = ev
        .iter()
        .position(|e| matches!(e, WorldEvent::PeaceConcluded { .. }))
        .unwrap();
    assert!(ended < pc);
    assert_eq!(last_peace(&w, AAA), Value::Realm(BBB));
    assert_eq!(last_peace(&w, BBB), Value::Realm(AAA));
    assert_eq!(counter(&w), f(2));
}

#[test]
fn automatic_war_end_does_not_run_on_peace() {
    let mut w = load(PEACE);
    apply(&mut w, SimCommand::DeclareWar { a: AAA, b: CCC });
    let ev = apply(
        &mut w,
        SimCommand::SetParent {
            realm: CCC,
            parent: Some(AAA),
        },
    );
    assert!(ev.iter().any(|e| matches!(e, WorldEvent::WarEnded { .. })));
    assert!(!ev
        .iter()
        .any(|e| matches!(e, WorldEvent::PeaceConcluded { .. })));
    assert_eq!(counter(&w), f(0));
}

#[test]
fn capitulation_does_not_run_on_peace() {
    let mut w = load(PEACE);
    // AI の CCC が唯一の県を失うと、日次処理で降伏して戦争が自動で終わる。
    apply(
        &mut w,
        SimCommand::SetRealmAi {
            realm: CCC,
            enabled: true,
        },
    );
    apply(&mut w, SimCommand::DeclareWar { a: AAA, b: CCC });
    apply(
        &mut w,
        SimCommand::SetController {
            province: ProvinceId(7),
            realm: AAA,
        },
    );
    let ev = steps(&mut w, 2 * DAY);
    assert!(ev.contains(&WorldEvent::RealmEliminated { realm: CCC }));
    assert!(ev.contains(&WorldEvent::WarEnded { a: AAA, b: CCC }));
    assert!(!ev
        .iter()
        .any(|e| matches!(e, WorldEvent::PeaceConcluded { .. })));
    assert_eq!(counter(&w), f(0));
}

#[test]
fn on_war_declared_binds_other() {
    let mut w = load(
        r#"{ "on_actions": { "on_war_declared": [
        { "effect": "with", "realm": "other", "effects": [ { "effect": "add_resource", "amount": "5" } ] } ] } }"#,
    );
    apply(&mut w, SimCommand::DeclareWar { a: CCC, b: AAA });
    // 両者の on_war_declared が相手に 5 ずつ渡す。
    assert_eq!(w.stockpile(AAA), f(55));
    assert_eq!(w.stockpile(CCC), f(55));
    assert_eq!(w.stockpile(BBB), f(50));
}

#[test]
fn peace_effect_from_script_also_concludes() {
    let mut w = load(
        r#"{
      "decisions": [ { "id": "end", "name": "end", "effects": [ { "effect": "make_peace", "target": "@BBB" } ] } ],
      "on_actions": { "on_peace": [
        { "effect": "set_variable", "variable": "global.counter", "value": "global.counter + 1" } ] } }"#,
    );
    apply(&mut w, SimCommand::DeclareWar { a: AAA, b: BBB });
    decide(&mut w, AAA, "end").unwrap();
    assert_eq!(counter(&w), f(2));
}

// ---- 上限 ----

#[test]
fn effect_ops_budget_stops_runaway_nesting_with_one_failure() {
    let leaf = r#"{ "effect": "set_variable", "variable": "global.counter", "value": "global.counter + 1" }"#;
    let mut body = leaf.to_string();
    for _ in 0..5 {
        body = format!(r#"{{ "effect": "every", "over": "provinces", "effects": [ {body} ] }}"#);
    }
    let mut w = load(&decision(
        "boom",
        &format!(r#"{body}, {{ "effect": "add_resource", "amount": "1" }}"#),
    ));
    let ev = decide(&mut w, AAA, "boom").unwrap();
    let fails = failures(&ev);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(fails[0].contains("200000"), "{fails:?}");
    assert!(counter(&w) < f(100_000));
    // 打ち切った後の効果も実行しない。
    assert_eq!(w.stockpile(AAA), f(50));
    // 4 段なら上限に届かない。
    let mut body = leaf.to_string();
    for _ in 0..4 {
        body = format!(r#"{{ "effect": "every", "over": "provinces", "effects": [ {body} ] }}"#);
    }
    let mut w = load(&decision("ok", &body));
    let ev = decide(&mut w, AAA, "ok").unwrap();
    assert!(failures(&ev).is_empty());
    assert_eq!(counter(&w), f(10_000));
}

// ---- セーブとリプレイ ----

#[test]
fn save_load_and_replay_keep_province_and_state_variables() {
    let events = r#"{
      "decisions": [ { "id": "build", "name": "build", "cooldown_days": 5, "effects": [
        { "effect": "best", "over": "states", "limit": "state.owner == realm", "score": "state.victory_points",
          "effects": [ { "effect": "set_variable", "variable": "state.factories", "value": "state.factories + 1" } ] } ],
        "ai_weight": "1" } ],
      "on_actions": { "on_monthly": [
        { "effect": "every", "over": "provinces", "limit": "province.owner == realm and province.is_land",
          "effects": [ { "effect": "set_variable", "variable": "province.population",
                         "value": "province.population + state_factories_bonus" } ] } ] } }"#
        .replace("state_factories_bonus", "province.state.factories + 1");
    let w = load(&events);
    assert_save_load_trajectory_eq(
        &w,
        |w| {
            for r in [AAA, BBB] {
                w.apply_command(SimCommand::SetRealmAi {
                    realm: r,
                    enabled: true,
                })
                .unwrap();
            }
        },
        DAY * 20 + 3,
        DAY * 40,
    );

    let mut a = load(&events);
    let mut rec = ReplayRecorder::start(&mut a, 3);
    rec.apply(
        &mut a,
        SimCommand::SetRealmAi {
            realm: BBB,
            enabled: true,
        },
    )
    .unwrap();
    rec.apply(
        &mut a,
        SimCommand::ExecuteDecision {
            realm: AAA,
            decision: "build".into(),
        },
    )
    .unwrap();
    steps(&mut a, DAY * 45);
    assert!(population(&a, 1) > f(100));
    assert!(factories(&a, 2) > f(0));
    let log = rec.finish(&a);
    let mut again = load(&events);
    ReplayLog::run(&mut again, &log).unwrap();
    assert_eq!(again.state_hash(), a.state_hash());
}
