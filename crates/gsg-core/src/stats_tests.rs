//! M7c-2 (宣言する数値・式で決まる強さ・条件・ステートと県の修正値・変数の毎日の変化) の単体テスト。
//! `units_tests.rs` の帯状マップを使う。
//!
//! ```text
//! P1 P2 P3 | P4 P5 P6 | P7 | P8   (S1 AAA | S2 BBB | S3 CCC | S4 DDD)、P9 は海、P10 は通れない (S2)
//! ```

use super::*;
use crate::ai::decide_daily;
use crate::command::SimCommand;
use crate::modifiers::ModifierSource;
use crate::replay::{ReplayLog, ReplayRecorder};
use crate::save::{SaveError, WorldSave};
use crate::test_support::{assert_save_load_trajectory_eq, TempDir};
use crate::types::LoadError;
use crate::units::tests::{apply, spawn, war, write_strip, AAA, BBB};

const CCC: RealmId = RealmId(3);
const DAY: u64 = 24;

const SCENARIO: &str = r#"{ "rules": { "unit_speed": 500, "initial_stockpile": 50, "recruit_cost": 10,
    "base_daily_income": 1, "province_daily_income": 2 },
  "ai_profiles": { "default": { "declare_war": false, "recruit": false } } }"#;

const VARS: &str = r#"{ "variables": [
    { "name": "realm.weariness", "type": "fixed", "min": 0, "max": 100 },
    { "name": "realm.morale", "type": "fixed", "default": 1 },
    { "name": "state.damage", "type": "fixed" },
    { "name": "province.fort_level", "type": "fixed" } ] }"#;

/// 完了の目安: 厭戦度 10 を超えた分だけ、20 以上のときに建設速度を下げる。
const WEARINESS: &str = r#"{
  "stats": [ { "id": "construction_speed", "scope": "realm", "base": "1", "min": 0, "max": 3,
               "display": { "good": "up", "unit": "percent", "decimals": 0 } } ],
  "modifiers": [ { "id": "war_exhausted", "when": "realm.weariness >= 20",
    "effects": [ { "target": "stat.construction_speed", "mult": "-(realm.weariness - 10) / 100" } ] } ]
}"#;

fn dir(mods: &str, vars: &str, events: Option<&str>) -> TempDir {
    let dir = write_strip(Some(SCENARIO), None);
    std::fs::write(dir.join("data/modifiers.json"), mods).unwrap();
    std::fs::write(dir.join("data/variables.json"), vars).unwrap();
    if let Some(e) = events {
        std::fs::write(dir.join("data/events.json"), e).unwrap();
    }
    dir
}

fn load(mods: &str, events: Option<&str>) -> World {
    World::load_from_dir(dir(mods, VARS, events)).unwrap_or_else(|e| panic!("{e}"))
}

fn load_err(mods: &str, vars: &str, events: Option<&str>) -> String {
    match World::load_from_dir(dir(mods, vars, events)) {
        Err(LoadError::Script { errors, .. }) => errors.join("\n"),
        Err(e) => e.to_string(),
        Ok(_) => panic!("ロードに成功してしまった"),
    }
}

fn steps(w: &mut World, n: u64) -> Vec<WorldEvent> {
    (0..n).flat_map(|_| w.step()).collect()
}

fn set(w: &mut World, name: &str, key: ScopeKey, v: &str) {
    let i = w.script().variable_index(name).unwrap();
    w.store_variable(i, key, Value::Fixed(fx(v)));
}

fn var(w: &World, name: &str, key: ScopeKey) -> Fixed {
    match w.variable_value(w.script().variable_index(name).unwrap(), key) {
        Some(Value::Fixed(v)) => v,
        v => panic!("{v:?}"),
    }
}

fn stat(w: &World, id: &str, key: ScopeKey) -> Fixed {
    w.stat_value(w.modifiers().stat_index(id).unwrap(), key).unwrap()
}

fn fx(s: &str) -> Fixed {
    s.parse().unwrap()
}

fn realm(r: RealmId) -> ScopeKey {
    ScopeKey::Realm(r)
}

fn st(i: u16) -> ScopeKey {
    ScopeKey::State(StateId(i))
}

fn pr(i: u16) -> ScopeKey {
    ScopeKey::Province(ProvinceId(i))
}

fn control(w: &mut World, p: u16, r: RealmId) {
    apply(w, SimCommand::SetController { province: ProvinceId(p), realm: r });
}

fn decide(w: &mut World, r: RealmId, id: &str) -> Vec<WorldEvent> {
    apply(w, SimCommand::ExecuteDecision { realm: r, decision: id.into() })
}

fn failures(events: &[WorldEvent]) -> Vec<(String, String)> {
    events
        .iter()
        .filter_map(|e| match e {
            WorldEvent::ScriptEffectFailed { source, reason, .. } => Some((source.clone(), reason.clone())),
            _ => None,
        })
        .collect()
}

// ---- 1. 完了の目安 ----

#[test]
fn war_weariness_lowers_construction_speed_next_day_with_the_reason_in_the_breakdown() {
    let mut w = load(WEARINESS, None);
    assert_eq!(stat(&w, "construction_speed", realm(AAA)), Fixed::ONE);
    set(&mut w, "realm.weariness", realm(AAA), "35");
    // 日中に変わっても、次の日次処理までは変わらない。
    assert_eq!(stat(&w, "construction_speed", realm(AAA)), Fixed::ONE);
    let events = steps(&mut w, DAY);
    assert!(failures(&events).is_empty());
    assert_eq!(stat(&w, "construction_speed", realm(AAA)), fx("0.75"));
    assert_eq!(stat(&w, "construction_speed", realm(BBB)), Fixed::ONE);

    let id = w.modifiers().stat_index("construction_speed").unwrap();
    let b = w.stat_breakdown(id, realm(AAA));
    assert_eq!((b.base, b.total_mult, b.value), (Fixed::ONE, fx("-0.25"), fx("0.75")));
    assert_eq!((b.min, b.max), (Some(Fixed::ZERO), Some(Fixed::from_int(3))));
    assert_eq!(b.contributions.len(), 1);
    let c = &b.contributions[0];
    assert_eq!((c.modifier.as_str(), c.name.as_str()), ("war_exhausted", "modifier.war_exhausted"));
    assert_eq!((&c.source, c.mult, c.scope), (&ModifierSource::Condition, fx("-0.25"), ScopeKind::Realm));

    // 条件を満たさなくなれば、行ごと消える。
    set(&mut w, "realm.weariness", realm(AAA), "19");
    steps(&mut w, DAY);
    assert_eq!(stat(&w, "construction_speed", realm(AAA)), Fixed::ONE);
    assert!(w.stat_breakdown(id, realm(AAA)).contributions.is_empty());
}

// ---- 2. 合成・side・占領 ----

const SCOPES: &str = r#"{
  "stats": [
    { "id": "by_owner", "scope": "state", "base": 10, "max": 40 },
    { "id": "by_controller", "scope": "state", "side": "controller", "base": 10 },
    { "id": "local", "scope": "province", "side": "controller", "base": "province.fort_level + 1" },
    { "id": "national", "scope": "realm", "base": "sum(states, if(state.owner == realm, state.stat.by_owner, 0))" } ],
  "modifiers": [
    { "id": "plan", "effects": [ { "target": "stat.by_owner", "add": 2 }, { "target": "stat.by_controller", "add": 2 },
                                 { "target": "stat.local", "mult": 1 } ] },
    { "id": "rail", "scope": "state", "effects": [ { "target": "stat.by_owner", "mult": 0.5 },
                                                   { "target": "stat.local", "add": 5 } ] },
    { "id": "hill", "scope": "province", "effects": [ { "target": "stat.local", "add": 0.5 } ] },
    { "id": "hub", "scope": "province", "effects": [ { "target": "stat.local", "add": 100 } ] } ],
  "province_tags": { "hill": ["hill"] }
}"#;

const SCOPE_EVENTS: &str = r#"{ "decisions": [
    { "id": "plan", "name": "plan", "effects": [ { "effect": "add_modifier", "id": "plan" } ] },
    { "id": "rail", "name": "rail", "effects": [ { "effect": "every", "over": "states", "limit": "state.owner == realm",
        "effects": [ { "effect": "add_modifier", "id": "rail", "days": 2 } ] } ] },
    { "id": "hub", "name": "hub", "effects": [ { "effect": "every", "over": "provinces", "limit": "province.id_is_first",
        "effects": [ { "effect": "add_modifier", "id": "hub" } ] } ] },
    { "id": "unhub", "name": "unhub", "effects": [ { "effect": "every", "over": "provinces",
        "limit": "province.has_modifier.hub", "effects": [ { "effect": "remove_modifier", "id": "hub" } ] } ] } ] }"#;

fn scopes() -> World {
    let vars = r#"{ "variables": [ { "name": "province.fort_level", "type": "fixed" },
        { "name": "province.id_is_first", "type": "bool" } ] }"#;
    let d = dir(SCOPES, vars, Some(SCOPE_EVENTS));
    let text = std::fs::read_to_string(d.join("data/provinces.json")).unwrap();
    let text = text.replace(r#""rgb":[2,2,2],"#, r#""rgb":[2,2,2],"tags":["hill"],"#);
    std::fs::write(d.join("data/provinces.json"), text).unwrap();
    let mut w = World::load_from_dir(d).unwrap_or_else(|e| panic!("{e}"));
    let i = w.script().variable_index("province.id_is_first").unwrap();
    w.store_variable(i, pr(1), Value::Bool(true));
    w
}

#[test]
fn stats_compose_from_realm_state_and_province_modifiers_by_side() {
    let mut w = scopes();
    assert_eq!(stat(&w, "by_owner", st(1)), Fixed::from_int(10));
    // 県のタグの修正値はロードの直後から効く。
    assert_eq!(stat(&w, "local", pr(2)), fx("1.5"));
    assert_eq!(stat(&w, "national", realm(AAA)), Fixed::from_int(10));

    decide(&mut w, AAA, "plan");
    let events = decide(&mut w, AAA, "rail");
    assert!(events.iter().any(|e| matches!(e,
        WorldEvent::PlaceModifierAdded { place: ModifierPlace::State(StateId(1)), modifier, until_day: Some(_) }
        if modifier == "rail")));
    // 定数の修正値は付いた瞬間に効く。(10 + 2) × 1.5 = 18
    assert_eq!(stat(&w, "by_owner", st(1)), Fixed::from_int(18));
    assert_eq!(stat(&w, "by_controller", st(1)), Fixed::from_int(12));
    // (1 + 5 + 0.5) × 2 = 13
    assert_eq!(stat(&w, "local", pr(2)), Fixed::from_int(13));
    // 国の数値の基礎値 (式) は次の日に読み直す。
    assert_eq!(stat(&w, "national", realm(AAA)), Fixed::from_int(10));
    steps(&mut w, DAY);
    assert_eq!(stat(&w, "national", realm(AAA)), Fixed::from_int(18));

    // P1・P2 を占領されると、S1 の支配国は BBB。所有国は AAA のまま。
    control(&mut w, 1, BBB);
    assert_eq!(w.state_controller(StateId(1)), AAA);
    control(&mut w, 2, BBB);
    assert_eq!(w.state_controller(StateId(1)), BBB);
    assert_eq!(stat(&w, "by_owner", st(1)), Fixed::from_int(18));
    assert_eq!(stat(&w, "by_controller", st(1)), Fixed::from_int(10));
    assert_eq!(stat(&w, "local", pr(2)), fx("6.5"));
    // 期限で外れる。
    let events = steps(&mut w, DAY);
    assert!(events.iter().any(|e| matches!(e,
        WorldEvent::PlaceModifierRemoved { place: ModifierPlace::State(StateId(1)), expired: true, .. })));
    assert_eq!(stat(&w, "by_owner", st(1)), Fixed::from_int(12));

    // 内訳は、陣営 → ステート → 県の順。
    let id = w.modifiers().stat_index("local").unwrap();
    decide(&mut w, BBB, "plan");
    let b = w.stat_breakdown(id, pr(2));
    let rows: Vec<_> = b.contributions.iter().map(|c| (c.modifier.as_str(), c.scope)).collect();
    assert_eq!(rows, [("plan", ScopeKind::Realm), ("hill", ScopeKind::Province)]);
    assert_eq!(b.value, stat(&w, "local", pr(2)));
}

#[test]
fn province_modifiers_attach_detach_and_are_readable_from_expressions() {
    let mut w = scopes();
    decide(&mut w, AAA, "hub");
    assert_eq!(stat(&w, "local", pr(1)), Fixed::from_int(101));
    assert_eq!(w.place_modifiers().len(), 1);
    let events = decide(&mut w, AAA, "unhub");
    assert!(events.iter().any(|e| matches!(e,
        WorldEvent::PlaceModifierRemoved { place: ModifierPlace::Province(ProvinceId(1)), expired: false, .. })));
    assert!(w.place_modifiers().is_empty());
    // 評価しない実体 (海・通れない土地・番号 0) は 0。
    for p in [0, 9, 10] {
        assert_eq!(stat(&w, "local", pr(p)), Fixed::ZERO, "P{p}");
    }
    assert_eq!(stat(&w, "national", realm(RealmId(0))), Fixed::ZERO);
}

#[test]
fn state_controller_prefers_the_owner_then_the_lowest_id_on_ties() {
    let mut w = scopes();
    control(&mut w, 1, BBB);
    control(&mut w, 2, CCC);
    // AAA・BBB・CCC が 1 県ずつ: 所有国。
    assert_eq!(w.state_controller(StateId(1)), AAA);
    control(&mut w, 3, RealmId(4));
    // BBB・CCC・DDD が 1 県ずつ: ID が最小の国。
    assert_eq!(w.state_controller(StateId(1)), BBB);
    assert_eq!(w.state_controller(StateId(0)), RealmId(0));
}

/// `scripted_effects` に渡るのは呼び出したときの陣営だけ。ステートと県の修正値は、中で束縛した場所に付く。
#[test]
fn place_modifiers_in_scripted_effects_attach_to_places_bound_inside() {
    let events = |body: &str| {
        format!(
            r#"{{ "scripted_effects": {{ "fortify": [ {body} ] }},
              "decisions": [
                {{ "id": "top", "name": "top", "effects": [ {{ "effect": "call", "name": "fortify" }} ] }},
                {{ "id": "province", "name": "province", "effects": [
                  {{ "effect": "best", "over": "provinces", "limit": "province.owner != realm", "score": "0",
                     "effects": [ {{ "effect": "call", "name": "fortify" }} ] }} ] }},
                {{ "id": "realm", "name": "realm", "effects": [
                  {{ "effect": "with", "realm": "@BBB", "effects": [ {{ "effect": "call", "name": "fortify" }} ] }} ] }} ] }}"#
        )
    };
    let mods = r#"{ "modifiers": [
        { "id": "alert", "effects": [ { "target": "unit_attack", "mult": 0.1 } ] },
        { "id": "rail", "scope": "state", "effects": [ { "target": "resource_income", "add": 1 } ] },
        { "id": "fort", "scope": "province", "effects": [ { "target": "unit_defense", "mult": 0.5 } ] } ] }"#;
    let body = r#"{ "effect": "add_modifier", "id": "alert" },
        { "effect": "every", "over": "states", "limit": "state.owner == realm",
          "effects": [ { "effect": "add_modifier", "id": "rail" } ] },
        { "effect": "every", "over": "provinces", "limit": "province.owner == realm and province.is_land",
          "effects": [ { "effect": "add_modifier", "id": "fort", "days": 3 } ] }"#;
    // 他国の県を束縛した場所から呼んでも、付くのは呼び出したときの陣営の場所。
    for (id, holder, state, lands) in [("top", AAA, 1, [1, 2, 3]), ("province", AAA, 1, [1, 2, 3]), ("realm", BBB, 2, [4, 5, 6])] {
        let mut w = load(mods, Some(&events(body)));
        let ev = decide(&mut w, AAA, id);
        assert!(failures(&ev).is_empty(), "{id}: {ev:?}");
        assert!(w.has_active_modifier(holder, "alert"), "{id}");
        assert_eq!(w.active_modifiers().len(), 1, "{id}");
        let places: Vec<_> = w.place_modifiers().keys().map(|&(_, key)| key).collect();
        let want: Vec<_> = lands.map(pr).into_iter().chain([st(state)]).collect();
        assert_eq!(places, want, "{id}");
    }
    // 中で束縛しない書き方は、県の中からしか呼ばなくてもロードエラー。
    let e = load_err(mods, VARS, Some(&events(r#"{ "effect": "add_modifier", "id": "fort" }"#)));
    assert!(e.contains("scripted_effects.fortify") && e.contains("province が束縛されていません"), "{e}");
}

// ---- 3. 循環と順序 ----

#[test]
fn cycles_through_stats_conditions_and_formulas_are_load_errors() {
    let stats = |a: &str, b: &str| {
        format!(
            r#"{{ "stats": [ {{ "id": "a", "scope": "realm", "base": {a} }},
                             {{ "id": "b", "scope": "realm", "base": {b} }} ] }}"#
        )
    };
    let e = load_err(&stats(r#""realm.stat.b""#, r#""realm.stat.a + 1""#), VARS, None);
    assert!(e.contains("realm.stat.a -> realm.stat.b -> realm.stat.a"), "{e}");
    let e = load_err(&stats(r#""realm.stat.a""#, "1"), VARS, None);
    assert!(e.contains("realm.stat.a -> realm.stat.a"), "{e}");

    // 条件を通した循環。
    let e = load_err(
        r#"{ "stats": [ { "id": "a", "scope": "realm", "base": 1 } ],
             "modifiers": [ { "id": "m", "when": "realm.stat.a > 0", "effects": [ { "target": "stat.a", "add": 1 } ] } ] }"#,
        VARS,
        None,
    );
    assert!(e.contains("realm.stat.a -> modifier m -> realm.stat.a"), "{e}");
    // `has_modifier` を通した循環。
    let e = load_err(
        r#"{ "modifiers": [ { "id": "m", "when": "not realm.has_modifier.n", "effects": [ { "target": "unit_attack", "add": 1 } ] },
                            { "id": "n", "when": "not realm.has_modifier.m", "effects": [ { "target": "unit_attack", "add": 1 } ] } ] }"#,
        VARS,
        None,
    );
    assert!(e.contains("modifier m -> modifier n -> modifier m"), "{e}");
    // `formulas` を通した循環。
    let vars = r#"{ "formulas": [ { "name": "realm.doubled", "type": "fixed", "expr": "realm.stat.a * 2" } ] }"#;
    let e = load_err(&stats(r#""realm.doubled""#, "1"), vars, None);
    assert!(e.contains("realm.doubled -> realm.stat.a -> realm.doubled"), "{e}");
}

#[test]
fn declaration_order_does_not_change_values() {
    let stats = [
        r#"{ "id": "a", "scope": "realm", "base": "realm.stat.b + realm.stat.c" }"#,
        r#"{ "id": "b", "scope": "realm", "base": "realm.stat.c * 2" }"#,
        r#"{ "id": "c", "scope": "realm", "base": "realm.weariness + 1" }"#,
    ];
    let mods = [
        r#"{ "id": "y", "when": "realm.stat.b > 5", "effects": [ { "target": "stat.a", "add": "realm.stat.c" } ] }"#,
        r#"{ "id": "z", "when": "realm.has_modifier.y", "effects": [ { "target": "stat.d", "mult": 1 } ] }"#,
    ];
    let d = r#"{ "id": "d", "scope": "realm", "base": 1 }"#;
    let file = |s: [&str; 4], m: [&str; 2]| {
        format!(r#"{{ "stats": [ {} ], "modifiers": [ {} ] }}"#, s.join(","), m.join(","))
    };
    let mut results = Vec::new();
    for text in [
        file([stats[0], stats[1], stats[2], d], mods),
        file([d, stats[2], stats[1], stats[0]], [mods[1], mods[0]]),
    ] {
        let mut w = load(&text, None);
        set(&mut w, "realm.weariness", realm(AAA), "3");
        steps(&mut w, DAY);
        // 依存の順に評価するので、同じ日のうちに c → b → y → a・z へ伝わる。
        let v: Vec<_> = ["a", "b", "c", "d"].iter().map(|s| stat(&w, s, realm(AAA))).collect();
        assert_eq!(v, [16, 8, 4, 2].map(Fixed::from_int));
        results.push((v, w.state_hash()));
    }
    assert_eq!(results[0], results[1]);
}

#[test]
fn invalid_definitions_are_load_errors() {
    let cases: &[(&str, &str)] = &[
        (r#"{ "stats": [ { "id": "a", "scope": "unit", "base": 1 } ] }"#, "scope は realm・state・province"),
        (r#"{ "stats": [ { "id": "a", "scope": "realm", "side": "owner", "base": 1 } ] }"#, "side を書けるのは"),
        (r#"{ "stats": [ { "id": "a", "scope": "realm", "base": 1, "min": 2, "max": 1 } ] }"#, "より大きい"),
        (r#"{ "stats": [ { "id": "a", "scope": "realm", "base": 1 }, { "id": "a", "scope": "state", "base": 1 } ] }"#, "重複"),
        (r#"{ "stats": [ { "id": "a", "scope": "realm", "base": 1, "display": { "decimals": 4 } } ] }"#, "decimals"),
        (r#"{ "stats": [ { "id": "a", "scope": "realm", "base": "state.damage" } ] }"#, "stat `a`.base"),
        (r#"{ "stats": [ { "id": "a", "scope": "realm", "base": "realm.is_top" } ] }"#, "fixed 型の式"),
        (r#"{ "modifiers": [ { "id": "m", "when": "realm.weariness", "effects": [ { "target": "unit_attack", "add": 1 } ] } ] }"#, "bool 型の式"),
        (r#"{ "modifiers": [ { "id": "m", "effects": [ { "target": "stat.none", "add": 1 } ] } ] }"#, "`none` は stats にありません"),
        (r#"{ "modifiers": [ { "id": "m", "scope": "state", "effects": [ { "target": "unit_attack", "add": 1 } ] } ] }"#, "unit_attack"),
        (r#"{ "modifiers": [ { "id": "m", "scope": "state", "effects": [ { "target": "unit_defense", "add": 1 } ] } ] }"#, "unit_defense"),
        (r#"{ "stats": [ { "id": "a", "scope": "realm", "base": 1 } ],
              "modifiers": [ { "id": "m", "scope": "province", "effects": [ { "target": "stat.a", "add": 1 } ] } ] }"#, "stat.a"),
        (r#"{ "modifiers": [ { "id": "m", "when": "true", "effects": [ { "target": "unit_attack", "add": 1 } ] } ],
              "province_tags": { "t": ["m"] } }"#, "when を持つ"),
        (r#"{ "modifiers": [ { "id": "m", "scope": "state", "effects": [ { "target": "resource_income", "add": 1 } ] } ],
              "province_tags": { "t": ["m"] } }"#, "state スコープ"),
    ];
    for (mods, want) in cases {
        let e = load_err(mods, VARS, None);
        assert!(e.contains(want), "{mods}\n=> {e}");
    }
    // 効果から、条件つきの修正値と、束縛されていない場所の修正値は付けられない。
    let events = |id: &str| {
        format!(r#"{{ "decisions": [ {{ "id": "d", "name": "d", "effects": [ {{ "effect": "add_modifier", "id": "{id}" }} ] }} ] }}"#)
    };
    let mods = r#"{ "modifiers": [
        { "id": "auto", "when": "true", "effects": [ { "target": "unit_attack", "add": 1 } ] },
        { "id": "local", "scope": "province", "effects": [ { "target": "unit_defense", "add": 1 } ] } ] }"#;
    assert!(load_err(mods, VARS, Some(&events("auto"))).contains("when を持つ"));
    assert!(load_err(mods, VARS, Some(&events("local"))).contains("province が束縛されていません"));
    // 変数の `daily`。
    let vars = |v: &str| format!(r#"{{ "variables": [ {v} ] }}"#);
    let e = load_err("{}", &vars(r#"{ "name": "realm.x", "type": "bool", "daily": "1" }"#), None);
    assert!(e.contains("daily"), "{e}");
    let e = load_err("{}", &vars(r#"{ "name": "realm.x", "type": "fixed", "daily": "state.owner" }"#), None);
    assert!(e.contains("daily"), "{e}");
}

// ---- 4. 保持・セーブ・リプレイ ----

const MIXED: &str = r#"{
  "stats": [ { "id": "speed", "scope": "state", "base": "1 + state.damage / 10" } ],
  "modifiers": [
    { "id": "tired", "when": "realm.weariness >= 2", "effects": [ { "target": "stat.speed", "mult": "-realm.weariness / 100" },
                                                                  { "target": "unit_attack", "mult": -0.1 } ] },
    { "id": "rubble", "scope": "state", "effects": [ { "target": "stat.speed", "add": "-state.damage / 20" },
                                                     { "target": "resource_income", "add": "-state.damage" } ] },
    { "id": "drive", "effects": [ { "target": "stat.speed", "add": "realm.weariness" } ] },
    { "id": "fort", "scope": "province", "effects": [ { "target": "unit_defense", "mult": "0.5 + realm_level" } ] } ]
}"#;

fn mixed() -> World {
    let mods = MIXED.replace("realm_level", "province.fort_level");
    let vars = r#"{ "variables": [
        { "name": "realm.weariness", "type": "fixed", "min": 0, "max": 100, "daily": "0.5" },
        { "name": "state.damage", "type": "fixed", "min": 0, "max": 10, "daily": "if(state.controller == state.owner, 0, 1)" },
        { "name": "province.fort_level", "type": "fixed" } ] }"#;
    let events = r#"{ "decisions": [ { "id": "wreck", "name": "wreck", "effects": [
        { "effect": "add_modifier", "id": "drive", "days": 4 },
        { "effect": "set_variable", "variable": "realm.weariness", "value": "realm.weariness + 7" },
        { "effect": "every", "over": "states", "limit": "state.owner == realm", "effects": [
            { "effect": "set_variable", "variable": "state.damage", "value": "3" },
            { "effect": "add_modifier", "id": "rubble", "days": 5 } ] },
        { "effect": "every", "over": "provinces", "limit": "province.owner == realm", "effects": [
            { "effect": "add_modifier", "id": "fort" } ] } ] } ] }"#;
    World::load_from_dir(dir(&mods, vars, Some(events))).unwrap_or_else(|e| panic!("{e}"))
}

fn mixed_setup(w: &mut World) {
    for _ in 0..3 {
        spawn(w, AAA, 3);
        spawn(w, BBB, 4);
    }
    war(w, AAA, BBB);
    control(w, 5, AAA);
    control(w, 6, AAA);
    steps(w, 10);
    decide(w, BBB, "wreck");
    let unit = w.units()[0].id;
    apply(w, SimCommand::MoveUnit { unit, to: ProvinceId(4) });
}

#[test]
fn held_values_survive_save_load_and_replay() {
    let w = mixed();
    // 決定の直後 (次の日次評価の前) と、日をまたいだ後。
    for t in [0, 5, DAY * 2 + 3] {
        let events = assert_save_load_trajectory_eq(&w, mixed_setup, t, DAY * 5);
        assert!(failures(&events).is_empty());
    }
    let mut a = w.clone();
    mixed_setup(&mut a);
    let save = a.to_save();
    assert!(!save.place_modifiers.is_empty() && !save.held_modifiers.is_empty() && !save.stat_bases.is_empty());
    // 保持した値を書き換えたセーブは拒否する。
    let mut bad = save.clone();
    bad.stat_bases[0].values[1] = Fixed::from_int(9);
    assert!(matches!(w.clone().apply_save(&bad), Err(SaveError::StateHashMismatch { .. })));
    let mut bad = save.clone();
    bad.held_modifiers[0].targets[0].target = 99;
    assert!(matches!(w.clone().apply_save(&bad), Err(SaveError::Invalid { .. })));
    let mut bad = save.clone();
    bad.place_modifiers[0].place = ModifierPlace::Province(ProvinceId(9));
    assert!(matches!(w.clone().apply_save(&bad), Err(SaveError::Invalid { .. })));
    let mut bad = save;
    bad.save_format_version = 10;
    assert!(matches!(w.clone().apply_save(&bad), Err(SaveError::Invalid { .. })));

    // リプレイ。
    let mut live = w.clone();
    let mut rec = ReplayRecorder::start(&mut live, 3);
    for tick in 0..DAY * 4 {
        if tick == 7 {
            rec.apply(&mut live, SimCommand::ExecuteDecision { realm: AAA, decision: "wreck".into() }).unwrap();
        }
        live.step();
    }
    let log = rec.finish(&live);
    let mut replayed = w.clone();
    ReplayLog::run(&mut replayed, &log).unwrap();
    assert_eq!(replayed.state_hash(), live.state_hash());
}

#[test]
fn strengths_of_a_modifier_added_by_an_effect_are_evaluated_immediately_and_then_daily() {
    let mut w = mixed();
    decide(&mut w, AAA, "wreck");
    // drive は weariness を変える前に付いたので 0、rubble は state.damage = 3 を見る。基礎値は前の評価のまま 1。
    assert_eq!(stat(&w, "speed", st(1)), fx("0.85"));
    steps(&mut w, DAY);
    // weariness 7 + 0.5、damage 3: (1.3 + 7.5 - 0.15) × (1 - 0.075)
    assert_eq!(stat(&w, "speed", st(1)), fx("8.65") * fx("0.925"));
}

// ---- 5. 収入 ----

const INCOME: &str = r#"{ "modifiers": [
    { "id": "industry", "scope": "state", "effects": [ { "target": "resource_income", "add": 10 } ] },
    { "id": "ruin", "scope": "state", "effects": [ { "target": "resource_income", "add": -100 } ] },
    { "id": "market", "scope": "province", "effects": [ { "target": "resource_income", "mult": 0.5 } ] },
    { "id": "tax", "effects": [ { "target": "resource_income", "mult": 1 } ] } ] }"#;

fn attach(w: &mut World, place: ModifierPlace, id: &str) {
    let m = w.modifiers().index(id).unwrap();
    w.add_place_modifier(place, m, None, "test", &mut Vec::new()).unwrap();
}

#[test]
fn state_income_is_split_among_provinces_and_follows_control() {
    let mut w = load(INCOME, None);
    let main = ResourceId(0);
    assert_eq!(w.daily_income(AAA), Fixed::from_int(7));
    attach(&mut w, ModifierPlace::State(StateId(1)), "industry");
    // 10 を 3 県に: 3.334, 3.333, 3.333 (合計はちょうど 10)。
    let yields: Vec<_> = (1..=3).map(|p| w.province_daily_yield(ProvinceId(p))[0]).collect();
    assert_eq!(yields, [fx("5.334"), fx("5.333"), fx("5.333")]);
    assert_eq!(w.daily_income(AAA), Fixed::from_int(17));
    attach(&mut w, ModifierPlace::Province(ProvinceId(1)), "market");
    assert_eq!(w.province_daily_yield(ProvinceId(1))[0], fx("8.001"));
    // 占領された県の分は支配国に入る。
    control(&mut w, 1, BBB);
    assert_eq!(w.daily_income(AAA), fx("1") + fx("10.666"));
    assert_eq!(w.daily_income(BBB), Fixed::from_int(7) + fx("8.001"));
    // 陣営の修正値は、県の産出の合計の後に掛かる。
    let tax = w.modifiers().index("tax").unwrap();
    w.add_modifier(BBB, tax, None, "test", &mut Vec::new()).unwrap();
    assert_eq!(w.daily_income(BBB), (Fixed::from_int(7) + fx("8.001")) * Fixed::from_int(2));
    // 内訳の合計が収入と一致し、県の分は 1 行にまとまる。
    let b = w.modifier_breakdown(BBB, ModifierTarget::new(ModifierKind::ResourceIncome));
    assert_eq!(b.value, w.daily_income(BBB));
    assert_eq!(b.contributions.len(), 2);
    assert_eq!(b.contributions[1].source, ModifierSource::Places { provinces: 1 });
    assert_eq!(b.base, Fixed::from_int(9));
    let b = w.province_income_breakdown(ProvinceId(1), main);
    assert_eq!((b.base, b.value, b.contributions.len()), (Fixed::from_int(2), fx("8.001"), 2));
    // 実際に入る量も同じ。
    let (before, income) = (w.stockpile(BBB), w.daily_income(BBB));
    steps(&mut w, DAY);
    assert_eq!(w.stockpile(BBB) - before, income);
    // 県の産出は 0 より小さくならない。
    attach(&mut w, ModifierPlace::State(StateId(3)), "ruin");
    assert_eq!(w.province_daily_yield(ProvinceId(7))[0], Fixed::ZERO);
    assert_eq!(w.daily_income(CCC), Fixed::ONE);
}

#[test]
fn split_share_adds_up_for_either_sign() {
    for total in ["10", "-10", "0.002", "-0.002", "0"] {
        let t = fx(total);
        let sum: Fixed = (0..7).map(|k| split_share(t, 7, k)).sum();
        assert_eq!(sum, t);
    }
}

// ---- 6. 要塞と AI ----

const FORT: &str = r#"{ "modifiers": [
    { "id": "fort", "scope": "province", "effects": [ { "target": "unit_defense", "mult": 3 } ] } ] }"#;

/// AAA が P2 に 2 部隊、BBB が P4 に `defenders` 部隊で交戦中の World。
fn front(fort: bool, defenders: usize) -> World {
    let mut w = load(FORT, None);
    for _ in 0..2 {
        spawn(&mut w, AAA, 3);
    }
    for _ in 0..defenders {
        spawn(&mut w, BBB, 4);
    }
    war(&mut w, AAA, BBB);
    if fort {
        attach(&mut w, ModifierPlace::Province(ProvinceId(4)), "fort");
    }
    w
}

#[test]
fn fort_reduces_defender_losses_and_keeps_the_ai_from_attacking() {
    let attacks = |w: &World| {
        decide_daily(w, AAA)
            .iter()
            .any(|c| matches!(c, SimCommand::MoveUnit { to: ProvinceId(4), .. }))
    };
    assert!(attacks(&front(false, 1)));
    assert!(!attacks(&front(true, 1)), "要塞に勝てない攻撃はしない");

    // 必要兵力の見積もりは、防御の倍率 4 (√4 = 2 倍の兵力) を含む。
    let (open, fort) = (front(false, 1), front(true, 1));
    let ids = |w: &World, r: RealmId| w.units().iter().filter(|u| u.owner == r).map(|u| u.id).collect::<Vec<_>>();
    let bonus = |w: &World, d: &[crate::types::UnitId]| w.attack_bonus(ProvinceId(4), &ids(w, AAA), d);
    let d = ids(&open, BBB);
    assert_eq!(bonus(&fort, &d), bonus(&open, &d) * Fixed::from_int(4));
    assert_eq!(bonus(&fort, &[]), bonus(&open, &[]) * Fixed::from_int(4), "守る部隊がまだいない県");

    // 同じ攻撃で、守る側の損害が減る。
    let fight = |mut w: World| {
        for u in ids(&w, AAA) {
            apply(&mut w, SimCommand::MoveUnit { unit: u, to: ProvinceId(4) });
        }
        steps(&mut w, DAY * 2);
        let side = |r| w.units().iter().filter(|u| u.owner == r).map(|u| u.strength).sum::<Fixed>();
        (side(AAA), side(BBB))
    };
    let ((a0, b0), (a1, b1)) = (fight(front(false, 2)), fight(front(true, 2)));
    assert!(b1 > b0 && a1 < a0, "要塞なし ({a0}, {b0}) / あり ({a1}, {b1})");

    // 要塞の外にいる同じ国の部隊には効かない。
    let mut w = front(true, 1);
    let outside = spawn(&mut w, BBB, 5);
    assert_eq!(w.unit_defense_value(w.unit(outside).unwrap()), Fixed::ONE);
    let b = w.defense_breakdown_at(BBB, ProvinceId(4));
    assert_eq!((b.value, b.contributions.len()), (Fixed::from_int(4), 1));
}

// ---- 7. 変数の毎日の自動変化 ----

#[test]
fn daily_changes_clamp_apply_together_and_report_failures() {
    let vars = r#"{ "variables": [
        { "name": "realm.up", "type": "fixed", "min": 0, "max": 1, "daily": "0.75", "access": "readonly" },
        { "name": "realm.a", "type": "fixed", "default": 1, "daily": "realm.b - realm.a" },
        { "name": "realm.b", "type": "fixed", "default": 5, "daily": "realm.a - realm.b" },
        { "name": "realm.weird", "type": "fixed", "default": 3, "daily": "1 / (realm.land_count - 3)" },
        { "name": "state.x", "type": "fixed", "daily": "1" },
        { "name": "province.x", "type": "fixed", "daily": "-1", "min": -1 },
        { "name": "global.days", "type": "fixed", "daily": "1" } ] }"#;
    let mut w = World::load_from_dir(dir("{}", vars, None)).unwrap_or_else(|e| panic!("{e}"));
    let events = steps(&mut w, DAY);
    assert_eq!(var(&w, "realm.up", realm(AAA)), fx("0.75"));
    // 同時の更新なので入れ替わる。
    assert_eq!((var(&w, "realm.a", realm(AAA)), var(&w, "realm.b", realm(AAA))), (Fixed::from_int(5), Fixed::ONE));
    // 陸地 3 の陣営 (AAA・BBB) は 0 で割るので変わらない。報告は変数ごとに 1 件。
    assert_eq!(var(&w, "realm.weird", realm(AAA)), Fixed::from_int(3));
    assert_eq!(var(&w, "realm.weird", realm(CCC)), fx("2.5"));
    let f = failures(&events);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].0, "variable realm.weird daily");
    assert!(!w.diagnostics().is_empty());
    let events = steps(&mut w, DAY);
    assert_eq!(var(&w, "realm.up", realm(AAA)), Fixed::ONE, "上限で止まる");
    assert_eq!(var(&w, "province.x", pr(1)), Fixed::from_int(-1), "下限で止まる");
    assert_eq!(var(&w, "province.x", pr(9)), Fixed::ZERO, "海は変えない");
    assert_eq!(var(&w, "state.x", st(1)), Fixed::from_int(2));
    assert_eq!(var(&w, "global.days", ScopeKey::Global), Fixed::from_int(2));
    assert_eq!(failures(&events).len(), 1);
}

#[test]
fn failed_strengths_and_conditions_count_as_zero_and_false() {
    let mods = r#"{ "stats": [ { "id": "a", "scope": "realm", "base": "1 / realm.weariness" },
                               { "id": "b", "scope": "realm", "base": 2 } ],
      "modifiers": [
        { "id": "cond", "when": "1 / realm.weariness > 0", "effects": [ { "target": "stat.b", "add": 10 } ] },
        { "id": "power", "when": "true", "effects": [ { "target": "stat.b", "add": "1 / realm.weariness" },
                                                      { "target": "stat.b", "add": 1 } ] } ] }"#;
    let mut w = load(mods, None);
    assert_eq!(w.diagnostics().len(), 3, "ロードの直後の評価も診断に残る");
    let events = steps(&mut w, DAY);
    assert_eq!(stat(&w, "a", realm(AAA)), Fixed::ZERO);
    assert_eq!(stat(&w, "b", realm(AAA)), Fixed::from_int(3));
    let sources: Vec<_> = failures(&events).into_iter().map(|f| f.0).collect();
    assert_eq!(sources, ["stat a base", "modifier cond", "modifier power"], "1 つにつき 1 日 1 件");
    set(&mut w, "realm.weariness", realm(AAA), "1");
    steps(&mut w, DAY);
    assert_eq!(stat(&w, "a", realm(AAA)), Fixed::ONE);
    assert_eq!(stat(&w, "b", realm(AAA)), Fixed::from_int(14));
}

#[test]
fn eliminated_realms_are_not_evaluated() {
    let mut w = load(WEARINESS, None);
    set(&mut w, "realm.weariness", realm(CCC), "50");
    control(&mut w, 7, BBB);
    steps(&mut w, DAY * 2);
    assert!(w.eliminated_realms().contains(&CCC));
    assert_eq!(stat(&w, "construction_speed", realm(CCC)), Fixed::ZERO);
    assert!(w.held.modifiers[0].is_empty());
}

#[test]
fn breakdowns_of_eliminated_realms_have_no_rows_and_add_up_to_zero() {
    let mods = r#"{ "stats": [ { "id": "s", "scope": "realm", "base": 2, "min": 1 } ],
      "modifiers": [ { "id": "m", "effects": [ { "target": "stat.s", "add": 3 } ] } ] }"#;
    let mut w = load(mods, None);
    let (s, m) = (w.modifiers().stat_index("s").unwrap(), w.modifiers().index("m").unwrap());
    w.add_modifier(CCC, m, None, "test", &mut Vec::new()).unwrap();
    let b = w.stat_breakdown(s, realm(CCC));
    assert_eq!((b.base, b.total_add, b.value, b.contributions.len()), (fx("2"), fx("3"), fx("5"), 1));
    control(&mut w, 7, BBB);
    steps(&mut w, DAY * 2);
    assert!(w.eliminated_realms().contains(&CCC));
    let b = w.stat_breakdown(s, realm(CCC));
    assert_eq!((b.base, b.total_add, b.value, b.contributions.len()), (Fixed::ZERO, Fixed::ZERO, Fixed::ZERO, 0));
}

#[test]
fn a_modifier_attached_to_many_places_reports_its_failure_once_a_day() {
    let mods = r#"{ "modifiers": [ { "id": "bad", "scope": "province",
      "effects": [ { "target": "unit_defense", "mult": "1 / province.fort_level" } ] } ] }"#;
    let events = r#"{ "decisions": [ { "id": "d", "name": "d", "effects": [
      { "effect": "every", "over": "provinces", "limit": "province.owner == realm",
        "effects": [ { "effect": "add_modifier", "id": "bad" } ] } ] } ] }"#;
    let mut w = load(mods, Some(events));
    let count = |ev: &[WorldEvent]| failures(ev).iter().filter(|f| f.0.starts_with("modifier bad")).count();
    let ev = decide(&mut w, AAA, "d");
    assert!(w.place_modifiers().len() >= 2, "複数の県に付いた");
    assert_eq!(count(&ev), 1, "{ev:?}");
    // 同じ日に別の陣営が付けても、増えない。次の日には、また 1 件だけ知らせる。
    assert_eq!(count(&decide(&mut w, BBB, "d")), 0);
    assert_eq!(count(&steps(&mut w, DAY)), 1);
    let save = w.to_save();
    assert_eq!(count(&steps(&mut w, DAY)), 1);
    // セーブを読み直したら、その日にもう一度知らせる。
    assert_eq!(count(&decide(&mut w, AAA, "d")), 0);
    w.apply_save(&save).unwrap();
    assert_eq!(count(&decide(&mut w, AAA, "d")), 1);
}

#[test]
fn removal_events_carry_the_strength_that_was_in_effect() {
    // 強さの符号が、期限切れの日にちょうど変わる。
    let mods = r#"{ "modifiers": [ { "id": "swing", "effects": [
      { "target": "unit_attack", "mult": "realm.weariness / 100 - 0.2" }, { "target": "unit_defense", "add": 1 } ] } ] }"#;
    let lost = |ev: &[WorldEvent]| {
        ev.iter()
            .find_map(|e| match e {
                WorldEvent::ModifierRemoved { lost, .. } => Some(lost.iter().map(|&(_, a, m)| (a, m)).collect::<Vec<_>>()),
                _ => None,
            })
            .expect("外れた")
    };
    let mut w = load(mods, None);
    let m = w.modifiers().index("swing").unwrap();
    w.add_modifier(AAA, m, Some(1), "test", &mut Vec::new()).unwrap();
    set(&mut w, "realm.weariness", realm(AAA), "50");
    let was = vec![(Fixed::ZERO, fx("-0.2")), (Fixed::ONE, Fixed::ZERO)];
    assert_eq!(lost(&steps(&mut w, DAY)), was, "期限切れ");
    set(&mut w, "realm.weariness", realm(AAA), "0");
    w.add_modifier(AAA, m, None, "test", &mut Vec::new()).unwrap();
    let mut ev = Vec::new();
    w.remove_modifier(AAA, m, &mut ev);
    assert_eq!(lost(&ev), was, "解除");
    // 同じ日に付け直したら、付け直したときの強さ。
    set(&mut w, "realm.weariness", realm(AAA), "50");
    w.add_modifier(AAA, m, None, "test", &mut Vec::new()).unwrap();
    let mut ev = Vec::new();
    w.remove_modifier(AAA, m, &mut ev);
    assert_eq!(lost(&ev)[0], (Fixed::ZERO, fx("0.3")));
}

#[test]
fn initial_values_can_read_stats_after_the_other_initial_values() {
    let vars = |initial: &str| {
        let body = VARS.trim_end().strip_suffix('}').unwrap();
        format!(r#"{body}, "formulas": [ {{ "name": "realm.pace", "type": "fixed", "expr": "realm.stat.construction_speed * 10" }} ],
            "initial": [ {initial} ] }}"#)
    };
    // 書いた順番によらず、厭戦度 → 数値 → 数値を読む初期値の順に決まる。式と has_modifier を通しても読める。
    let a = r#"{ "variable": "realm.weariness", "target": "AAA", "value": "30" }"#;
    let b = r#"{ "variable": "realm.morale", "target": "AAA", "value": "realm.pace" }"#;
    let c = r#"{ "variable": "state.damage", "target": 1, "value": "if(state.owner.has_modifier.war_exhausted, 4, 1)" }"#;
    let worlds: Vec<World> = [[a, b, c], [c, b, a]]
        .iter()
        .map(|i| World::load_from_dir(dir(WEARINESS, &vars(&i.join(",")), None)).unwrap_or_else(|e| panic!("{e}")))
        .collect();
    for w in &worlds {
        assert_eq!(var(w, "realm.morale", realm(AAA)), fx("8"), "10 × (1 - 0.2)");
        assert_eq!(var(w, "state.damage", st(1)), fx("4"));
        assert_eq!(stat(w, "construction_speed", realm(AAA)), fx("0.8"));
        assert!(w.diagnostics().is_empty());
    }
    assert_eq!(worlds[0].state_hash(), worlds[1].state_hash());
    assert_eq!(worlds[0].data_hash(), worlds[1].data_hash());
    // 範囲外の値は、今までどおりロードエラー。
    let narrow = vars(b).replace(r#""default": 1"#, r#""default": 1, "max": 5"#);
    let e = load_err(WEARINESS, &narrow, None);
    assert!(e.contains("realm.morale"), "{e}");
}

#[test]
fn initial_values_chained_through_stats_are_set_in_dependency_order() {
    // a → 厭戦度 → 数値 b → 士気。b は、条件つきの修正値の条件と強さを通して厭戦度を読む。
    let mods = r#"{ "stats": [ { "id": "a", "scope": "realm", "base": 30 }, { "id": "b", "scope": "realm", "base": 1 } ],
      "modifiers": [ { "id": "tired", "when": "realm.weariness >= 20",
                       "effects": [ { "target": "stat.b", "add": "realm.weariness" } ] } ] }"#;
    let vars = |initial: &[&str]| {
        let body = VARS.trim_end().strip_suffix('}').unwrap();
        format!(r#"{body}, "initial": [ {} ] }}"#, initial.join(","))
    };
    let first = r#"{ "variable": "realm.weariness", "target": "AAA", "value": "realm.stat.a" }"#;
    let second = r#"{ "variable": "realm.morale", "target": "AAA", "value": "realm.stat.b" }"#;
    for order in [[first, second], [second, first]] {
        let w = World::load_from_dir(dir(mods, &vars(&order), None)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(var(&w, "realm.weariness", realm(AAA)), fx("30"));
        assert_eq!(var(&w, "realm.morale", realm(AAA)), fx("31"));
        assert_eq!(stat(&w, "b", realm(AAA)), fx("31"), "ロードの後の値と一致する");
    }
    // 自分の変数を使う数値を読むと、順番が決まらない。
    let e = load_err(mods, &vars(&[r#"{ "variable": "realm.weariness", "target": "AAA", "value": "realm.stat.b" }"#]), None);
    assert!(e.contains("決める順番がありません") && e.contains("realm.weariness"), "{e}");
}

// ---- 8. 使わないシナリオ ----

#[test]
fn scenarios_without_evaluated_values_keep_hashes_and_saves() {
    // 陣営の定数の修正値だけなら、セーブに新しい欄は出ず、v10 としても読める。
    let plain = r#"{ "modifiers": [ { "id": "m", "effects": [ { "target": "unit_attack", "mult": "0.5" } ] } ] }"#;
    let w = load(plain, None);
    assert!(!w.modifiers().has_place_state());
    assert_eq!(w.held, HeldValues::default());
    let text = w.to_save().to_json_pretty();
    for key in ["place_modifiers", "held_modifiers", "stat_bases"] {
        assert!(!text.contains(key));
    }
    let v10 = text.replace(r#""save_format_version": 12"#, r#""save_format_version": 10"#);
    let mut x = w.clone();
    x.apply_save(&WorldSave::from_json(&v10).unwrap()).unwrap();
    assert_eq!(x.state_hash(), w.state_hash());
    // 数の書き方 (数・数の文字列) で data_hash は変わらない。
    let numeric = load(&plain.replace(r#""0.5""#, "0.5"), None);
    assert_eq!(numeric.data_hash(), w.data_hash());
    // 定数だけの数値も、動的状態を足さない。
    let w = load(r#"{ "stats": [ { "id": "a", "scope": "province", "base": 1 } ] }"#, None);
    assert!(!w.modifiers().has_place_state());
    assert_eq!(stat(&w, "a", pr(1)), Fixed::ONE);
}
