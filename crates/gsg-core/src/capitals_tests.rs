//! M5a Step 4 (勝利点と臨時首都) の単体テスト。`units_tests.rs` の帯状マップに州タグと勝利点を足して使う。
//!
//! ```text
//! P1* P2 P3 | P4* P5 P6 | P7 | P8   (AAA | BBB | CCC | DDD、* = capital)
//! VP: 10  2  2 |  8  5  1 |  3 |  0
//! ```

use crate::command::SimCommand;
use crate::fixed::Fixed;
use crate::modifiers::{ModifierKind, ModifierSource, ModifierTarget};
use crate::save::{SaveError, WorldSave};
use crate::script::{Bindings, Value};
use crate::test_support::{assert_save_load_trajectory_eq, TempDir};
use crate::types::{LoadError, ProvinceId, RealmId, WorldEvent};
use crate::units::tests::{apply, mv, p, spawn, war, write_strip, AAA, BBB, CCC, DDD};
use crate::world::World;

const DAY: u64 = 24;

const SCENARIO: &str = r#"{ "rules": { "unit_speed": 500, "initial_stockpile": 0,
    "base_daily_income": 1, "province_daily_income": 1, "recovery_per_day": 2,
    "combat_damage_rate": 0, "capital_tag": "capital" } }"#;

const PROVINCES: &str = r#"{"sea_rgb":[0,0,255],"provinces":[
    {"id":1,"name":"P1","rgb":[1,1,1],"state_id":1,"tags":["capital"],"victory_points":10},
    {"id":2,"name":"P2","rgb":[2,2,2],"state_id":1,"victory_points":2},
    {"id":3,"name":"P3","rgb":[3,3,3],"state_id":1,"victory_points":2},
    {"id":4,"name":"P4","rgb":[4,4,4],"state_id":2,"tags":["capital"],"victory_points":8},
    {"id":5,"name":"P5","rgb":[5,5,5],"state_id":2,"victory_points":5},
    {"id":6,"name":"P6","rgb":[6,6,6],"state_id":2,"victory_points":1},
    {"id":7,"name":"P7","rgb":[7,7,7],"state_id":3,"victory_points":3},
    {"id":8,"name":"P8","rgb":[8,8,8],"state_id":4},
    {"id":9,"name":"Sea","rgb":[9,9,9],"kind":"sea"},
    {"id":10,"name":"Alps","rgb":[10,10,10],"kind":"impassable","state_id":2}]}"#;

const MODIFIERS: &str = r#"{
  "modifiers": [
    { "id": "capital", "effects": [ { "target": "resource_income", "add": 3 } ] },
    { "id": "temporary_capital", "effects": [ { "target": "resource_income", "add": 1 } ] },
    { "id": "capital_lost", "effects": [ { "target": "unit_attack", "mult": -0.5 } ] }
  ],
  "province_tags": { "capital": ["capital"], "@temporary_capital": ["temporary_capital"] }
}"#;

/// 本来の首都の陥落で `capital_lost` を付ける (臨時首都とイベントの順を見るため)。
const EVENTS: &str = r#"{ "on_actions": { "on_province_controller_changed": [
  { "effect": "if",
    "limit": "province.tag.capital and province.owner == realm and province.controller != realm",
    "then": [ { "effect": "add_modifier", "id": "capital_lost", "days": 90 } ] }
] } }"#;

fn dir(scenario: &str, provinces: &str, modifiers: Option<&str>, events: Option<&str>) -> TempDir {
    let dir = write_strip(Some(scenario), None);
    std::fs::write(dir.join("data/provinces.json"), provinces).unwrap();
    if let Some(m) = modifiers {
        std::fs::write(dir.join("data/modifiers.json"), m).unwrap();
    }
    if let Some(e) = events {
        std::fs::write(dir.join("data/events.json"), e).unwrap();
    }
    dir
}

fn load() -> World {
    World::load_from_dir(dir(SCENARIO, PROVINCES, Some(MODIFIERS), Some(EVENTS)))
        .unwrap_or_else(|e| panic!("{e}"))
}

fn load_err(scenario: &str, provinces: &str, modifiers: Option<&str>) -> String {
    match World::load_from_dir(dir(scenario, provinces, modifiers, None)) {
        Err(LoadError::Script { errors, .. }) => errors.join("\n"),
        Err(e) => e.to_string(),
        Ok(_) => panic!("ロードに成功してしまった"),
    }
}

fn set_controller(w: &mut World, province: u16, realm: RealmId) -> Vec<WorldEvent> {
    apply(w, SimCommand::SetController { province: p(province), realm })
}

fn capital_events(events: &[WorldEvent]) -> Vec<(RealmId, Option<ProvinceId>, Option<ProvinceId>)> {
    events
        .iter()
        .filter_map(|e| match *e {
            WorldEvent::TemporaryCapitalChanged { realm, from, to } => Some((realm, from, to)),
            _ => None,
        })
        .collect()
}

fn income() -> ModifierTarget {
    ModifierTarget::new(ModifierKind::ResourceIncome)
}

#[test]
fn original_capitals_come_from_the_tag_and_load_time_ownership() {
    let w = load();
    assert_eq!(w.capital_tag(), Some("capital"));
    assert_eq!(w.original_capital(AAA), Some(p(1)));
    assert_eq!(w.original_capital(BBB), Some(p(4)));
    assert_eq!((w.original_capital(CCC), w.original_capital(DDD)), (None, None));
    assert_eq!(w.original_capital_of(p(4)), Some(BBB));
    assert_eq!(w.original_capital_of(p(5)), None);
    assert!(w.temporary_capitals().is_empty());
    assert_eq!(w.province_victory_points(p(1)), 10);
    assert_eq!(w.province_victory_points(p(8)), 0);
    assert_eq!(w.province_victory_points(p(99)), 0);
}

#[test]
fn losing_the_capital_makes_the_highest_vp_province_a_temporary_capital() {
    let mut w = load();
    // 本来の首都を失う → 残りの所有かつ支配する県で VP 最大の P5 (5)。
    let ev = set_controller(&mut w, 4, AAA);
    assert_eq!(capital_events(&ev), [(BBB, None, Some(p(5)))]);
    assert_eq!(w.temporary_capital(BBB), Some(p(5)));
    assert_eq!(w.temporary_capital_of(p(5)), Some(BBB));
    assert_eq!(w.original_capital(BBB), Some(p(4)), "本来の首都は変わらない");
    // 支配の変化の後、その on_actions (首都陥落の修正値) より前に出る。
    let pos = |f: &dyn Fn(&WorldEvent) -> bool| ev.iter().position(f).unwrap();
    let changed = pos(&|e| matches!(e, WorldEvent::ProvinceControllerChanged { .. }));
    let temp = pos(&|e| matches!(e, WorldEvent::TemporaryCapitalChanged { .. }));
    let lost = pos(&|e| matches!(e, WorldEvent::ModifierAdded { .. }));
    assert!(changed < temp && temp < lost, "{ev:?}");

    // 臨時首都も失えば次の候補 (P6) へ移る。
    let ev = set_controller(&mut w, 5, AAA);
    assert_eq!(capital_events(&ev), [(BBB, Some(p(5)), Some(p(6)))]);
    // VP の高い自領を取り返すとそちらへ戻る。
    let ev = set_controller(&mut w, 5, BBB);
    assert_eq!(capital_events(&ev), [(BBB, Some(p(6)), Some(p(5)))]);
    // 本来の首都を取り返すと消える。
    let ev = set_controller(&mut w, 4, BBB);
    assert_eq!(capital_events(&ev), [(BBB, Some(p(5)), None)]);
    assert!(w.temporary_capitals().is_empty());
    // 関係の無い支配の変化では出ない。
    let ev = set_controller(&mut w, 7, DDD);
    assert!(capital_events(&ev).is_empty());
}

#[test]
fn ties_go_to_the_lower_id_and_only_owned_and_controlled_land_counts() {
    let mut w = load();
    // P2 と P3 は同じ VP 2 → ID の小さい P2。
    set_controller(&mut w, 1, BBB);
    assert_eq!(w.temporary_capital(AAA), Some(p(2)));
    // AAA が占領した他国の県 (P5、VP 5) は候補にならない (所有していない)。
    set_controller(&mut w, 5, AAA);
    assert_eq!(w.temporary_capital(AAA), Some(p(2)));
    // 全土を失うと臨時首都は無い。
    set_controller(&mut w, 2, BBB);
    set_controller(&mut w, 3, BBB);
    assert_eq!(w.temporary_capital(AAA), None);
    // 占領地 P5 だけでは首都にならないが、自領の P3 を取り返すとそこが臨時首都。
    let ev = set_controller(&mut w, 3, AAA);
    assert_eq!(capital_events(&ev), [(AAA, None, Some(p(3)))]);
    // 所有の変化 (SetOwner) でも計算し直す: AAA が S2 を得ると (BBB の支配地は AAA の支配に移る)、
    // P4 (VP 8) が候補になる。BBB は本来の首都を所有ごと失い、残る土地も無い。
    let ev = apply(&mut w, SimCommand::SetOwner { state: crate::types::StateId(2), realm: AAA });
    assert_eq!(capital_events(&ev), [(AAA, Some(p(3)), Some(p(4)))]);
    assert_eq!(w.temporary_capital(BBB), None);
}

#[test]
fn temporary_capital_modifier_contributes_with_its_own_source() {
    let mut w = load();
    let base = w.daily_income(BBB);
    set_controller(&mut w, 4, AAA);
    // 首都 (+3) と県 1 つを失い、臨時首都 (+1) を得る。
    assert_eq!(w.daily_income(BBB), base - Fixed::from_int(3 + 1) + Fixed::ONE);
    let b = w.modifier_breakdown(BBB, income());
    let src: Vec<_> = b.contributions.iter().map(|c| (c.modifier.as_str(), c.source.clone())).collect();
    assert_eq!(src, [("temporary_capital", ModifierSource::TemporaryCapital { province: p(5) })]);
    let json = serde_json::to_string(&b).unwrap();
    assert!(json.contains(r#""kind":"temporary_capital","province":5"#), "{json}");
    // 取った側には臨時首都の寄与は無い (首都の静的な寄与だけ)。
    let a = w.modifier_breakdown(AAA, income());
    assert!(a.contributions.iter().all(|c| c.modifier == "capital"), "{a:?}");
    // 奪還で外れる。
    set_controller(&mut w, 4, BBB);
    assert_eq!(w.daily_income(BBB), base);
}

#[test]
fn battle_capture_refreshes_and_state_survives_save_load() {
    let w = load();
    let setup = |w: &mut World| {
        war(w, AAA, BBB);
        let u = spawn(w, AAA, 3);
        mv(w, u, 4).unwrap();
    };
    let mut x = w.clone();
    setup(&mut x);
    let mut events = Vec::new();
    for _ in 0..2 * DAY {
        events.extend(x.step());
    }
    assert_eq!(capital_events(&events), [(BBB, None, Some(p(5)))]);
    assert_eq!(x.temporary_capital(BBB), Some(p(5)));
    let json = x.to_save().to_json_pretty();
    assert!(json.contains("\"temporary_capitals\""), "{json}");
    // 臨時首都をまたぐ継続軌跡 (P4 を取った後にセーブし、さらに P5 へ進む)。
    let setup2 = |w: &mut World| {
        setup(w);
        for _ in 0..2 * DAY {
            w.step();
        }
        let u = w.units().last().unwrap().id;
        mv(w, u, 5).unwrap();
    };
    let events = assert_save_load_trajectory_eq(&w, setup2, 1, 3 * DAY);
    assert_eq!(capital_events(&events), [(BBB, Some(p(5)), Some(p(6)))], "{events:?}");
}

#[test]
fn saves_are_checked_against_the_recomputed_temporary_capital() {
    let mut w = load();
    set_controller(&mut w, 4, AAA);
    let save = w.to_save();
    assert_eq!(save.save_format_version, crate::save::SAVE_FORMAT_VERSION);
    let text = save.to_json_pretty();
    let mut fresh = load();
    fresh.apply_save(&WorldSave::from_json(&text).unwrap()).unwrap();
    assert_eq!(fresh.temporary_capital(BBB), Some(p(5)));
    assert_eq!(fresh.state_hash(), w.state_hash());

    let edit = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        f(&mut v);
        load().apply_save(&WorldSave::from_json(&v.to_string()).unwrap()).unwrap_err()
    };
    // 支配から決まる値と違う臨時首都は拒否する。
    let err = edit(&|v| v["temporary_capitals"][0]["province"] = 6.into());
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    let err = edit(&|v| v["temporary_capitals"] = serde_json::json!([]));
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    // v6 のセーブに temporary_capitals があるのは不正。
    let err = edit(&|v| v["save_format_version"] = 6.into());
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    // 臨時首都の無い v6 のセーブは読める。
    let mut v: serde_json::Value = serde_json::from_str(&load().to_save().to_json_pretty()).unwrap();
    assert!(v.get("temporary_capitals").is_none());
    v["save_format_version"] = 6.into();
    load().apply_save(&WorldSave::from_json(&v.to_string()).unwrap()).unwrap();
}

#[test]
fn expressions_read_victory_points_and_temporary_capitals() {
    let mut w = load();
    let eval = |w: &World, src: &str, b: Bindings| w.eval_expr(src, b).unwrap();
    let prov = |id: u16| Bindings { province: Some(p(id)), ..Bindings::default() };
    assert_eq!(eval(&w, "province.victory_points", prov(1)), Value::Fixed(Fixed::from_int(10)));
    assert_eq!(eval(&w, "province.victory_points", prov(8)), Value::Fixed(Fixed::ZERO));
    assert_eq!(eval(&w, "province.is_temporary_capital", prov(5)), Value::Bool(false));
    assert_eq!(eval(&w, "realm.has_temporary_capital", Bindings::realm(BBB)), Value::Bool(false));
    set_controller(&mut w, 4, AAA);
    assert_eq!(eval(&w, "province.is_temporary_capital", prov(5)), Value::Bool(true));
    assert_eq!(eval(&w, "realm.has_temporary_capital", Bindings::realm(BBB)), Value::Bool(true));
    assert_eq!(eval(&w, "realm.has_temporary_capital", Bindings::realm(AAA)), Value::Bool(false));
}

#[test]
fn without_capital_tag_nothing_changes_and_vp_only_touches_data_hash() {
    let plain_scenario = r#"{ "rules": { "unit_speed": 500, "initial_stockpile": 0,
        "base_daily_income": 1, "province_daily_income": 1, "recovery_per_day": 2,
        "combat_damage_rate": 0 } }"#;
    let without_vp = PROVINCES.replace(r#","victory_points":10"#, "");
    let a = World::load_from_dir(dir(plain_scenario, PROVINCES, None, None)).unwrap();
    let b = World::load_from_dir(dir(plain_scenario, &without_vp, None, None)).unwrap();
    assert_ne!(a.data_hash(), b.data_hash(), "VP は data_hash に入る");
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(a.capital_tag(), None);
    assert_eq!(a.original_capital(AAA), None);
    let mut a = a;
    set_controller(&mut a, 1, BBB);
    assert!(a.temporary_capitals().is_empty());
    // VP が全部 0 なら data_hash は VP の無いデータと同じ。
    let zeros = without_vp
        .replace(r#","victory_points":2"#, r#","victory_points":0"#)
        .replace(r#","victory_points":8"#, "")
        .replace(r#","victory_points":5"#, "")
        .replace(r#","victory_points":1"#, "")
        .replace(r#","victory_points":3"#, "");
    let none = zeros.replace(r#","victory_points":0"#, "");
    let z = World::load_from_dir(dir(plain_scenario, &zeros, None, None)).unwrap();
    let n = World::load_from_dir(dir(plain_scenario, &none, None, None)).unwrap();
    assert_eq!(z.data_hash(), n.data_hash());
    // capital_tag は data_hash に入る。
    let t = World::load_from_dir(dir(SCENARIO, &none, None, None)).unwrap();
    assert_ne!(t.data_hash(), n.data_hash());
}

#[test]
fn static_validation_reports_bad_capital_tags_vp_and_reserved_names() {
    let err = load_err(&SCENARIO.replace(r#""capital_tag": "capital""#, r#""capital_tag": "hq""#), PROVINCES, None);
    assert!(err.contains("capital_tag"), "{err}");
    let err = load_err(&SCENARIO.replace(r#""capital_tag": "capital""#, r#""capital_tag": "Bad Tag""#), PROVINCES, None);
    assert!(err.contains("capital_tag"), "{err}");
    let err = load_err(SCENARIO, &PROVINCES.replace(r#""victory_points":10"#, r#""victory_points":10001"#), None);
    assert!(err.contains("victory_points"), "{err}");
    let err = load_err(SCENARIO, &PROVINCES.replace(r#""victory_points":10"#, r#""victory_points":-1"#), None);
    assert!(!err.is_empty());
    // `@temporary_capital` は capital_tag が必要。未知の予約名は誤り。
    let plain = SCENARIO.replace(r#", "capital_tag": "capital""#, "");
    let err = load_err(&plain, PROVINCES, Some(MODIFIERS));
    assert!(err.contains("capital_tag"), "{err}");
    let err = load_err(SCENARIO, PROVINCES, Some(&MODIFIERS.replace("@temporary_capital", "@capital")));
    assert!(err.contains("予約名"), "{err}");
    let err = load_err(
        SCENARIO,
        PROVINCES,
        Some(&MODIFIERS.replace(r#""@temporary_capital": ["temporary_capital"]"#, r#""@temporary_capital": ["nope"]"#)),
    );
    assert!(err.contains("nope"), "{err}");
}

#[test]
fn temporary_capital_combat_modifier_applies_only_while_it_exists() {
    // 攻防の修正値を臨時首都に付けても、臨時首都がある間だけ効く。
    let m = r#"{ "modifiers": [ { "id": "rally", "effects": [ { "target": "unit_defense", "mult": 0.5 } ] } ],
        "province_tags": { "@temporary_capital": ["rally"] } }"#;
    let mut w = World::load_from_dir(dir(SCENARIO, PROVINCES, Some(m), None)).unwrap();
    let u = spawn(&mut w, BBB, 6);
    let unit = w.unit(u).unwrap().clone();
    assert_eq!(w.unit_defense_value(&unit), Fixed::ONE);
    assert!(w.combat_uniform());
    set_controller(&mut w, 4, AAA);
    assert_eq!(w.unit_defense_value(&unit), Fixed::from_milli(1500));
    assert!(!w.combat_uniform());
    for q in [5, 6] {
        set_controller(&mut w, q, AAA);
    }
    assert_eq!(w.temporary_capital(BBB), None, "全土を失えば無い");
    assert_eq!(w.unit_defense_value(&unit), Fixed::ONE);
}

// ---- M7a-2: 式 `realm.capital` ----

fn capital_of(w: &World, realm: RealmId) -> Value {
    w.eval_expr("realm.capital", Bindings::realm(realm)).unwrap()
}

/// 各陸県が `realm` の首都と等しいか (等しい県の一覧)。
fn matching_provinces(w: &World, realm: RealmId) -> Vec<u16> {
    (1..w.provinces.len() as u16)
        .filter(|&i| {
            let scope = Bindings { realm: Some(realm), province: Some(p(i)), ..Bindings::default() };
            w.eval_expr("realm.capital == province", scope).unwrap() == Value::Bool(true)
        })
        .collect()
}

#[test]
fn realm_capital_stays_the_same_while_occupied_and_with_a_temporary_capital() {
    let mut w = load();
    assert_eq!((w.capital(AAA), w.capital(BBB)), (Some(p(1)), Some(p(4))));
    assert_eq!((capital_of(&w, AAA), capital_of(&w, BBB)), (Value::Province(p(1)), Value::Province(p(4))));
    assert_eq!(matching_provinces(&w, AAA), [1]);
    war(&mut w, AAA, BBB);
    set_controller(&mut w, 1, BBB);
    assert_eq!(w.temporary_capital(AAA), Some(p(2)), "臨時首都がある");
    assert_eq!(capital_of(&w, AAA), Value::Province(p(1)), "臨時首都は返さない");
    set_controller(&mut w, 1, AAA);
    assert_eq!(capital_of(&w, AAA), Value::Province(p(1)));
}

#[test]
fn realm_capital_does_not_change_when_another_realm_owns_the_capital() {
    let mut w = load();
    apply(&mut w, SimCommand::Annex { target: BBB, by: AAA });
    assert_eq!(w.province_owner(p(4)), AAA);
    assert_eq!(capital_of(&w, AAA), Value::Province(p(1)), "取り込んだ首都は自国の首都にならない");
    assert_eq!(matching_provinces(&w, AAA), [1]);
    assert_eq!(capital_of(&w, BBB), Value::Province(p(4)), "滅んだ国の首都の記録も変わらない");
}

#[test]
fn realm_capital_is_no_province_without_a_capital() {
    // 首都の無い国と無所属。
    let w = load();
    // `capital_tag` の無いシナリオ (州タグ `capital` はある)。
    let no_rule = SCENARIO.replace(r#", "capital_tag": "capital""#, "");
    assert_ne!(no_rule, SCENARIO);
    let modifiers = MODIFIERS.replace(r#", "@temporary_capital": ["temporary_capital"]"#, "");
    let plain = World::load_from_dir(dir(&no_rule, PROVINCES, Some(&modifiers), None)).unwrap();
    for (w, realm) in [(&w, CCC), (&w, RealmId(0)), (&plain, AAA), (&plain, RealmId(0))] {
        assert_eq!(w.capital(realm), None);
        assert_eq!(capital_of(w, realm), Value::Province(ProvinceId(0)));
        assert_eq!(matching_provinces(w, realm), Vec::<u16>::new(), "どの県とも等しくならない");
    }
}

#[test]
fn realm_capital_is_type_checked_and_its_name_is_reserved() {
    let load_with = |file: &str, json: &str| {
        let d = dir(SCENARIO, PROVINCES, Some(MODIFIERS), None);
        std::fs::write(d.join(file), json).unwrap();
        match World::load_from_dir(d) {
            Err(LoadError::Script { errors, .. }) => errors.join("\n"),
            other => panic!("{file}: ロードエラーのはず: {:?}", other.map(|_| ())),
        }
    };
    // 型の誤りはロード時に見つかる。
    let e = load_with(
        "data/events.json",
        &EVENTS.replace("province.tag.capital and", "realm.capital == realm and"),
    );
    assert!(e.contains("province") && e.contains("realm"), "{e}");
    // 同じ名前のカスタム変数・式は、組み込みと重なるので使えない。
    for json in [
        r#"{ "variables": [ { "name": "realm.capital", "type": "province" } ] }"#,
        r#"{ "formulas": [ { "name": "realm.capital", "type": "fixed", "expr": "1" } ] }"#,
    ] {
        let e = load_with("data/variables.json", json);
        assert!(e.contains("realm.capital"), "{e}");
    }
}
