//! M5a Step 1 (修正値・州タグ・`on_actions`・診断) の単体テスト。`units_tests.rs` の帯状マップに
//! 州タグを足して使う。
//!
//! ```text
//! P1* P2 P3 | P4* P5m P6 | P7 | P8   (AAA | BBB | CCC | DDD、* = capital、m = metropolis)
//! ```

use crate::command::SimCommand;
use crate::fixed::Fixed;
use crate::modifiers::{compose, ModifierKind, ModifierSource, ModifierTarget};
use crate::test_support::{assert_save_load_trajectory_eq, TempDir};
use crate::types::{BattleSide, LoadError, RealmId, UnitId, WorldEvent};
use crate::units::tests::{apply, mv, p, spawn, war, write_strip, AAA, BBB, CCC};
use crate::world::World;

const DAY: u64 = 24;

fn fx(s: &str) -> Fixed {
    s.parse().unwrap()
}

const SCENARIO: &str = r#"{ "rules": { "unit_speed": 500, "initial_stockpile": 0,
    "base_daily_income": 1, "province_daily_income": 1, "recruit_cost": 10,
    "recovery_per_day": 2, "combat_damage_rate": 0 } }"#;

/// `write_strip` の州に `tags` を足したもの。
const PROVINCES: &str = r#"{"sea_rgb":[0,0,255],"provinces":[
    {"id":1,"name":"P1","rgb":[1,1,1],"state_id":1,"tags":["capital"]},
    {"id":2,"name":"P2","rgb":[2,2,2],"state_id":1},
    {"id":3,"name":"P3","rgb":[3,3,3],"state_id":1},
    {"id":4,"name":"P4","rgb":[4,4,4],"state_id":2,"tags":["capital"]},
    {"id":5,"name":"P5","rgb":[5,5,5],"state_id":2,"tags":["metropolis"]},
    {"id":6,"name":"P6","rgb":[6,6,6],"state_id":2},
    {"id":7,"name":"P7","rgb":[7,7,7],"state_id":3},
    {"id":8,"name":"P8","rgb":[8,8,8],"state_id":4},
    {"id":9,"name":"Sea","rgb":[9,9,9],"kind":"sea"},
    {"id":10,"name":"Alps","rgb":[10,10,10],"kind":"impassable","state_id":2}]}"#;

const MODIFIERS: &str = r#"{
  "modifiers": [
    { "id": "metropolis", "effects": [ { "target": "resource_income", "mult": 0.5 } ] },
    { "id": "capital", "name": "loc.capital", "effects": [ { "target": "resource_income", "add": 3 } ] },
    { "id": "capital_lost", "effects": [
        { "target": "unit_attack", "mult": -0.5 }, { "target": "unit_defense", "mult": -0.5 } ] },
    { "id": "drill", "effects": [ { "target": "unit_speed", "mult": 1 },
        { "target": "reinforce_rate", "add": 3 }, { "target": "recruit_cost", "mult": -0.5 } ] }
  ],
  "province_tags": { "capital": ["capital"], "metropolis": ["metropolis"] }
}"#;

/// 首都陥落 → 90 日の戦闘力低下 → 奪還で解除、をデータだけで書いたもの。
const CAPITAL_EVENTS: &str = r#"{ "on_actions": { "on_province_controller_changed": [
  { "effect": "if",
    "limit": "province.tag.capital and province.owner == realm and province.controller != realm",
    "then": [ { "effect": "add_modifier", "id": "capital_lost", "days": 90 } ] },
  { "effect": "if",
    "limit": "province.tag.capital and province.owner == realm and province.controller == realm",
    "then": [ { "effect": "remove_modifier", "id": "capital_lost" } ] }
] } }"#;

fn dir(scenario: &str, modifiers: Option<&str>, events: Option<&str>) -> TempDir {
    let dir = write_strip(Some(scenario), None);
    std::fs::write(dir.join("data/provinces.json"), PROVINCES).unwrap();
    if let Some(m) = modifiers {
        std::fs::write(dir.join("data/modifiers.json"), m).unwrap();
    }
    if let Some(e) = events {
        std::fs::write(dir.join("data/events.json"), e).unwrap();
    }
    dir
}

fn load(modifiers: Option<&str>, events: Option<&str>) -> World {
    World::load_from_dir(dir(SCENARIO, modifiers, events)).unwrap_or_else(|e| panic!("{e}"))
}

fn load_err(modifiers: &str, events: Option<&str>) -> String {
    match World::load_from_dir(dir(SCENARIO, Some(modifiers), events)) {
        Err(LoadError::Script { errors, .. }) => errors.join("\n"),
        Err(e) => e.to_string(),
        Ok(_) => panic!("ロードに成功してしまった"),
    }
}

fn steps(w: &mut World, n: u64) -> Vec<WorldEvent> {
    (0..n).flat_map(|_| w.step()).collect()
}

fn income(kind: ModifierKind) -> ModifierTarget {
    ModifierTarget::new(kind)
}

// ---- 合成式 ----

#[test]
fn compose_clamps_and_floors_the_multiplier_at_zero() {
    let (b, z) = (Fixed::from_int(10), Fixed::ZERO);
    assert_eq!(compose(b, z, z, None, None), b);
    assert_eq!(compose(b, Fixed::from_int(2), fx("0.5"), None, None), Fixed::from_int(18));
    // Σmult が -1 以下なら 0 に張り付く (負にならない)。
    assert_eq!(compose(b, z, fx("-1"), None, None), Fixed::ZERO);
    assert_eq!(compose(b, z, fx("-3.5"), Some(fx("-100")), None), Fixed::ZERO);
    // 下限・上限。
    assert_eq!(compose(b, Fixed::from_int(-20), z, Some(Fixed::ZERO), None), Fixed::ZERO);
    assert_eq!(compose(b, Fixed::from_int(20), z, None, Some(Fixed::from_int(25))), Fixed::from_int(25));
    assert_eq!(compose(b, z, fx("-0.25"), Some(Fixed::from_int(9)), None), Fixed::from_int(9));
}

#[test]
fn bounds_section_limits_the_composed_value() {
    let m = r#"{ "modifiers": [ { "id": "slow", "effects": [ { "target": "unit_speed", "mult": -2 } ] } ],
        "bounds": { "unit_speed": { "min": 100 } } }"#;
    let ev = r#"{ "on_actions": { "on_startup": [ { "effect": "add_modifier", "id": "slow" } ] } }"#;
    let w = load(Some(m), Some(ev));
    let speed = w.modified_value(AAA, income(ModifierKind::UnitSpeed), Fixed::from_int(500));
    assert_eq!(speed, Fixed::from_int(100), "max(0, 1 - 2) = 0 を下限 100 で止める");
}

// ---- ファイルが無いとき ----

#[test]
fn without_modifiers_file_values_are_the_base_and_save_has_no_modifiers() {
    let mut w = World::load_from_dir(write_strip(Some(SCENARIO), None)).unwrap();
    assert!(!w.modifiers().is_present());
    assert!(w.tag_names().is_empty());
    assert_eq!(w.daily_income(AAA), Fixed::from_int(4));
    let b = w.modifier_breakdown(AAA, income(ModifierKind::ResourceIncome));
    assert!(b.contributions.is_empty());
    assert_eq!(b.value, b.base);
    steps(&mut w, 3 * DAY);
    let json = w.to_save().to_json_pretty();
    assert!(!json.contains("\"modifiers\""));
}

#[test]
fn tags_alone_change_data_hash_but_not_state_hash() {
    let plain = World::load_from_dir(write_strip(Some(SCENARIO), None)).unwrap();
    let tagged = load(None, None);
    assert_ne!(plain.data_hash(), tagged.data_hash(), "州タグは静的データ");
    assert_eq!(plain.state_hash(), tagged.state_hash(), "タグだけでは動的状態は同じ");
    assert!(tagged.province_has_tag(p(1), "capital"));
    assert!(!tagged.province_has_tag(p(2), "capital"));
    assert_eq!(tagged.tag_names(), ["capital", "metropolis"]);
    // 対応 (province_tags) が無ければタグは収入に効かない。
    assert_eq!(tagged.daily_income(AAA), Fixed::from_int(4));
}

// ---- 州タグの静的な寄与と内訳 ----

#[test]
fn province_tags_contribute_to_the_controlling_realm_with_a_breakdown() {
    let mut w = load(Some(MODIFIERS), None);
    // AAA: 1 + 3 州 = 4、首都 +3 → 7。
    assert_eq!(w.daily_income(AAA), Fixed::from_int(7));
    // BBB: 1 + 3 州 = 4、首都 +3、大都市 ×1.5 → 10.5。
    assert_eq!(w.daily_income(BBB), fx("10.5"));
    let b = w.modifier_breakdown(BBB, income(ModifierKind::ResourceIncome));
    assert_eq!(b.base, Fixed::from_int(4));
    let ids: Vec<&str> = b.contributions.iter().map(|c| c.modifier.as_str()).collect();
    assert_eq!(ids, ["capital", "metropolis"], "修正値の id 昇順");
    assert_eq!(b.contributions[0].name, "loc.capital");
    assert_eq!(b.contributions[1].name, "modifier.metropolis", "表示名のキーの既定");
    assert_eq!(
        b.contributions[0].source,
        ModifierSource::ProvinceTag { province: p(4), tag: "capital".into() }
    );
    assert_eq!((b.total_add, b.total_mult, b.value), (Fixed::from_int(3), fx("0.5"), fx("10.5")));
    // 支配が移れば寄与も移る (所有ではなく支配)。
    w.apply_command(SimCommand::SetController { province: p(4), realm: AAA }).unwrap();
    assert_eq!(w.daily_income(AAA), Fixed::from_int(1 + 4 + 6));
    let b = w.modifier_breakdown(AAA, income(ModifierKind::ResourceIncome));
    let provinces: Vec<_> = b
        .contributions
        .iter()
        .map(|c| match &c.source {
            ModifierSource::ProvinceTag { province, .. } => province.0,
            ModifierSource::Active { .. } | ModifierSource::TemporaryCapital { .. } => 0,
        })
        .collect();
    assert_eq!(provinces, [1, 4], "同じ修正値なら州 ID 昇順");
    // 収入は実際の資源にも入る。
    let before = w.stockpile(AAA);
    steps(&mut w, DAY);
    assert_eq!(w.stockpile(AAA) - before, Fixed::from_int(11));
}

#[test]
fn file_order_of_modifiers_does_not_change_values_or_breakdown_order() {
    let reordered = r#"{
  "province_tags": { "metropolis": ["metropolis"], "capital": ["capital"] },
  "modifiers": [
    { "id": "drill", "effects": [ { "target": "recruit_cost", "mult": -0.5 },
        { "target": "reinforce_rate", "add": 3 }, { "target": "unit_speed", "mult": 1 } ] },
    { "id": "capital_lost", "effects": [
        { "target": "unit_defense", "mult": -0.5 }, { "target": "unit_attack", "mult": -0.5 } ] },
    { "id": "capital", "name": "loc.capital", "effects": [ { "target": "resource_income", "add": 3 } ] },
    { "id": "metropolis", "effects": [ { "target": "resource_income", "mult": 0.5 } ] }
  ]
}"#;
    let mut a = load(Some(MODIFIERS), Some(CAPITAL_EVENTS));
    let mut b = load(Some(reordered), Some(CAPITAL_EVENTS));
    for w in [&mut a, &mut b] {
        war(w, AAA, BBB);
        let u = spawn(w, AAA, 3);
        mv(w, u, 5).unwrap();
    }
    for _ in 0..10 * DAY {
        assert_eq!(a.step(), b.step());
        assert_eq!(a.state_hash(), b.state_hash());
    }
    for realm in [AAA, BBB] {
        for kind in ModifierKind::ALL {
            assert_eq!(
                a.modifier_breakdown(realm, income(kind)),
                b.modifier_breakdown(realm, income(kind))
            );
        }
    }
}

// ---- 首都陥落 → 90 日 → 奪還で解除 (データだけ) ----

fn capital_world() -> World {
    load(Some(MODIFIERS), Some(CAPITAL_EVENTS))
}

/// AAA の部隊が BBB の首都 P4 を取るまで進める。戻り値は取った日。
fn capture_bbb_capital(w: &mut World) -> (UnitId, u64) {
    war(w, AAA, BBB);
    let u = spawn(w, AAA, 3);
    mv(w, u, 4).unwrap();
    for _ in 0..DAY {
        let ev = w.step();
        if ev.iter().any(|e| matches!(e, WorldEvent::ProvinceControllerChanged { province, .. } if *province == p(4))) {
            return (u, w.clock().day_index());
        }
    }
    panic!("P4 を取れない");
}

#[test]
fn capital_fall_applies_a_timed_debuff_and_recapture_removes_it() {
    let mut w = capital_world();
    let bbb_unit = spawn(&mut w, BBB, 6);
    let (aaa_unit, day) = capture_bbb_capital(&mut w);
    assert!(w.has_active_modifier(BBB, "capital_lost"));
    assert!(!w.has_active_modifier(AAA, "capital_lost"), "取った側には付かない");
    let active = w.realm_active_modifiers(BBB);
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].1.until_day, Some(day + 90));
    assert_eq!(active[0].1.source, "on_province_controller_changed");
    let bu = w.unit(bbb_unit).unwrap().clone();
    assert_eq!(w.unit_attack_value(&bu), fx("0.5"));
    assert_eq!(w.unit_defense_value(&bu), fx("0.5"));
    let au = w.unit(aaa_unit).unwrap().clone();
    assert_eq!(w.unit_attack_value(&au), Fixed::ONE);
    // 内訳に残り日数が出る。式からも読める。
    let b = w.modifier_breakdown(BBB, income(ModifierKind::UnitAttack));
    assert_eq!(b.contributions[0].remaining_days, Some(90));
    assert_eq!(
        w.eval_expr("realm.has_modifier.capital_lost", crate::script::Bindings::realm(BBB)),
        Ok(crate::script::Value::Bool(true))
    );
    // 首都の収入は取った側へ移る。
    assert_eq!(w.daily_income(AAA), Fixed::from_int(1 + 4 + 6));

    // 10 日後、AAA の部隊が引き、BBB の部隊が首都を取り返すと即座に外れる。
    steps(&mut w, 10 * DAY);
    mv(&mut w, aaa_unit, 3).unwrap();
    steps(&mut w, DAY);
    mv(&mut w, bbb_unit, 4).unwrap();
    let mut removed = false;
    for _ in 0..3 * DAY {
        for e in w.step() {
            if let WorldEvent::ModifierRemoved { realm, modifier, expired } = e {
                assert_eq!((realm, modifier.as_str(), expired), (BBB, "capital_lost", false));
                removed = true;
            }
        }
        if removed {
            break;
        }
    }
    assert!(removed, "奪還で外れる");
    assert_eq!(w.provinces[4].controller, Some(BBB));
    assert!(w.active_modifiers().is_empty());
    let bu = w.unit(bbb_unit).unwrap().clone();
    assert_eq!(w.unit_attack_value(&bu), Fixed::ONE);
}

#[test]
fn annexing_a_realm_runs_on_province_controller_changed_hooks() {
    // 併合で支配が移ったプロヴィンスでも `on_province_controller_changed` が走る。
    // 新しい支配者 (= 併合した側) が所有・支配するようになった州に印を付けるフック。
    let events = r#"{ "on_actions": { "on_province_controller_changed": [
        { "effect": "if",
          "limit": "province.owner == realm and province.controller == realm",
          "then": [ { "effect": "add_modifier", "id": "drill", "days": 30 } ] }
    ] } }"#;
    let mut w = load(Some(MODIFIERS), Some(events));
    let until_day = Some(w.clock().day_index() + 30);

    // BBB(2) の州 2 (P4, P5, P6) を AAA(1) が併合する。
    let r = w
        .apply_command(SimCommand::Annex { target: BBB, by: AAA })
        .unwrap();
    let added = WorldEvent::ModifierAdded {
        realm: AAA,
        modifier: "drill".into(),
        until_day,
    };
    assert_eq!(
        r.events,
        vec![
            WorldEvent::RealmAnnexed {
                target: BBB,
                by: AAA,
                states_transferred: 1,
                provinces_transferred: 3,
            },
            WorldEvent::ProvinceControllerChanged {
                province: p(4),
                old_controller: BBB,
                new_controller: AAA,
            },
            WorldEvent::ProvinceControllerChanged {
                province: p(5),
                old_controller: BBB,
                new_controller: AAA,
            },
            WorldEvent::ProvinceControllerChanged {
                province: p(6),
                old_controller: BBB,
                new_controller: AAA,
            },
            // フックは 1 プロヴィンスにつき 1 回 (新しい支配者として) 走る。
            added.clone(),
            added.clone(),
            added,
        ]
    );
    assert!(w.has_active_modifier(AAA, "drill"));
    assert!(!w.has_active_modifier(BBB, "drill"), "併合された側には付かない");
    assert_eq!(w.realm_active_modifiers(AAA)[0].1.source, "on_province_controller_changed");
}

#[test]
fn timed_modifier_expires_at_the_day_boundary_and_survives_save_load() {
    let w = capital_world();
    let setup = |w: &mut World| {
        war(w, AAA, BBB);
        let u = spawn(w, AAA, 3);
        mv(w, u, 4).unwrap();
    };
    // 2 日目にセーブ (首都は陥落済み)、期限 (90 日) をまたいで比べる。
    let events = assert_save_load_trajectory_eq(&w, setup, 2 * DAY, 92 * DAY);
    let expired: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, WorldEvent::ModifierRemoved { expired: true, .. }))
        .collect();
    assert_eq!(expired.len(), 1, "{expired:?}");
    // セーブの JSON に入っている。
    let mut x = w.clone();
    setup(&mut x);
    steps(&mut x, 2 * DAY);
    let json = x.to_save().to_json_pretty();
    assert!(json.contains("\"capital_lost\"") && json.contains("\"until_day\""), "{json}");
    // 期限の日の日次処理で外れる。
    let day = x.realm_active_modifiers(BBB)[0].1.until_day.unwrap();
    while x.clock().day_index() < day - 1 {
        x.step();
    }
    assert!(x.has_active_modifier(BBB, "capital_lost"));
    steps(&mut x, DAY);
    assert!(!x.has_active_modifier(BBB, "capital_lost"));
}

#[test]
fn v5_save_loads_with_no_active_modifiers_and_v5_with_modifiers_is_rejected() {
    use crate::save::{SaveError, WorldSave, OLDEST_SUPPORTED_SAVE_FORMAT_VERSION};
    // 修正値を使わないシナリオの v5 セーブ (形は v6 の空と同じ)。
    let mut w = World::load_from_dir(write_strip(Some(SCENARIO), None)).unwrap();
    steps(&mut w, 2 * DAY);
    let mut v: serde_json::Value = serde_json::from_str(&w.to_save().to_json_pretty()).unwrap();
    v["save_format_version"] = OLDEST_SUPPORTED_SAVE_FORMAT_VERSION.into();
    let save = WorldSave::from_json(&v.to_string()).unwrap();
    let mut fresh = World::load_from_dir(write_strip(Some(SCENARIO), None)).unwrap();
    fresh.apply_save(&save).unwrap();
    assert_eq!(fresh.state_hash(), w.state_hash());
    // modifiers.json のあるシナリオでも、修正値の付いていない v5 セーブは読める。
    let mut c = capital_world();
    steps(&mut c, DAY);
    let mut v: serde_json::Value = serde_json::from_str(&c.to_save().to_json_pretty()).unwrap();
    v["save_format_version"] = OLDEST_SUPPORTED_SAVE_FORMAT_VERSION.into();
    let mut other = capital_world();
    other.apply_save(&WorldSave::from_json(&v.to_string()).unwrap()).unwrap();
    assert!(other.active_modifiers().is_empty());
    // v5 に modifiers があるのは不正。
    let mut c = capital_world();
    capture_bbb_capital(&mut c);
    let mut v: serde_json::Value = serde_json::from_str(&c.to_save().to_json_pretty()).unwrap();
    v["save_format_version"] = OLDEST_SUPPORTED_SAVE_FORMAT_VERSION.into();
    let err = capital_world()
        .apply_save(&WorldSave::from_json(&v.to_string()).unwrap())
        .unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    // 未知の修正値 id も不正。
    let mut v: serde_json::Value = serde_json::from_str(&c.to_save().to_json_pretty()).unwrap();
    v["modifiers"][0]["id"] = "nope".into();
    let err = capital_world()
        .apply_save(&WorldSave::from_json(&v.to_string()).unwrap())
        .unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
}

// ---- 戦闘・移動・補充・編成への結線 ----

/// AAA に `weak` (攻撃 -20%) が付いたワールドで、`attackers` 部隊が `defenders` 部隊を攻める
/// (乱数の振れ幅 0)。必要兵力の判定と実際の勝者を返す。
fn duel_with_attack_modifier(attackers: usize, defenders: usize) -> (bool, Option<BattleSide>) {
    let scenario = r#"{ "rules": { "unit_speed": 500, "combat_spread_permille": 0, "defender_bonus": 1 } }"#;
    let m = r#"{ "modifiers": [ { "id": "weak", "effects": [ { "target": "unit_attack", "mult": -0.2 } ] } ] }"#;
    let ev = r#"{ "on_actions": { "on_startup": [
        { "effect": "if", "limit": "realm == @AAA", "then": [ { "effect": "add_modifier", "id": "weak" } ] } ] } }"#;
    let mut w = World::load_from_dir(dir(scenario, Some(m), Some(ev))).unwrap();
    assert!(w.has_active_modifier(AAA, "weak") && !w.has_active_modifier(BBB, "weak"));
    war(&mut w, AAA, BBB);
    let atk: Vec<UnitId> = (0..attackers).map(|_| spawn(&mut w, AAA, 3)).collect();
    let def: Vec<UnitId> = (0..defenders).map(|_| spawn(&mut w, BBB, 4)).collect();
    let total = |w: &World, list: &[UnitId]| -> Fixed { list.iter().map(|&u| w.unit(u).unwrap().strength).sum() };
    let bonus = w.attack_bonus(p(4), &atk, &def);
    assert_eq!(bonus, fx("1.25"), "1 × 1 ÷ 0.8");
    let favorable = total(&w, &atk) >= crate::combat::required_attack_strength_with(total(&w, &def), bonus);
    for &a in &atk {
        mv(&mut w, a, 5).unwrap();
    }
    for _ in 0..20_000 {
        for e in w.step() {
            if let WorldEvent::BattleEnded { winner, .. } = e {
                return (favorable, winner);
            }
        }
    }
    panic!("決着しない");
}

#[test]
fn required_strength_matches_the_battle_with_modifiers_and_zero_spread() {
    // √1.25 ≈ 1.118: 9 対 8 (1.125) は勝ち、10 対 9 (1.111) は負け。修正値なしなら両方勝つ。
    assert_eq!(duel_with_attack_modifier(9, 8), (true, Some(BattleSide::Attacker)));
    assert_eq!(duel_with_attack_modifier(10, 9), (false, Some(BattleSide::Defender)));
}

#[test]
fn zero_attack_multiplier_makes_any_attack_unfavorable() {
    // 攻撃 ×0 (mult -1) の側は与ダメージ 0。必要兵力は「届かない」(補正 = 最大) にする。
    let scenario = r#"{ "rules": { "unit_speed": 500, "combat_spread_permille": 0, "defender_bonus": 1 } }"#;
    let m = r#"{ "modifiers": [ { "id": "broken", "effects": [ { "target": "unit_attack", "mult": -1 } ] } ] }"#;
    let ev = r#"{ "on_actions": { "on_startup": [
        { "effect": "if", "limit": "realm == @AAA", "then": [ { "effect": "add_modifier", "id": "broken" } ] } ] } }"#;
    let mut w = World::load_from_dir(dir(scenario, Some(m), Some(ev))).unwrap();
    war(&mut w, AAA, BBB);
    let atk: Vec<UnitId> = (0..10).map(|_| spawn(&mut w, AAA, 3)).collect();
    let def = vec![spawn(&mut w, BBB, 4)];
    let bonus = w.attack_bonus(p(4), &atk, &def);
    assert_eq!(bonus, Fixed::MAX);
    let atk_total: Fixed = atk.iter().map(|&u| w.unit(u).unwrap().strength).sum();
    let def_total = w.unit(def[0]).unwrap().strength;
    assert!(atk_total < crate::combat::required_attack_strength_with(def_total, bonus));
}

#[test]
fn speed_reinforce_and_recruit_cost_use_the_owner_modifiers() {
    let ev = r#"{ "on_actions": { "on_startup": [
        { "effect": "if", "limit": "realm == @AAA", "then": [ { "effect": "add_modifier", "id": "drill" } ] } ] } }"#;
    let mut w = load(Some(MODIFIERS), Some(ev));
    // 速さ ×2: 500 → 1000。1 辺 (1250) を 2 tick で渡る (修正値なしなら 3 tick)。
    let a = spawn(&mut w, AAA, 1);
    let b = spawn(&mut w, BBB, 6);
    assert_eq!(w.unit_speed_value(w.unit(a).unwrap()), Fixed::from_int(1000));
    assert_eq!(w.unit_speed_value(w.unit(b).unwrap()), Fixed::from_int(500));
    mv(&mut w, a, 2).unwrap();
    mv(&mut w, b, 5).unwrap();
    assert_eq!(w.unit_eta_ticks(a), Some(2));
    assert_eq!(w.unit_eta_ticks(b), Some(3));
    steps(&mut w, 2);
    assert_eq!(w.unit(a).unwrap().location, p(2));
    assert_eq!(w.unit(b).unwrap().location, p(6));
    // 編成の費用 ×0.5: 10 → 5。
    assert_eq!(w.recruit_costs(AAA, crate::catalog::UnitTypeId(0))[0], Fixed::from_int(5));
    assert_eq!(w.recruit_costs(BBB, crate::catalog::UnitTypeId(0))[0], Fixed::from_int(10));
    w.add_stockpile(AAA, Fixed::from_int(6));
    let ev = apply(&mut w, SimCommand::RecruitUnit { owner: AAA, province: p(1), unit_type: None });
    assert!(ev.iter().any(|e| matches!(e, WorldEvent::UnitRecruited { cost, .. } if *cost == Fixed::from_int(5))));
    // 補充: 1 日 2 + 3 = 5。
    assert_eq!(w.reinforce_rate(AAA), Fixed::from_int(5));
    assert_eq!(w.reinforce_rate(BBB), Fixed::from_int(2));
    let max = w.unit(a).unwrap().strength;
    w.apply_command(SimCommand::SetStrength { unit: a, strength: max - Fixed::from_int(20) }).unwrap();
    w.apply_command(SimCommand::SetStrength { unit: b, strength: max - Fixed::from_int(20) }).unwrap();
    while w.unit(a).unwrap().movement.is_some() || w.unit(b).unwrap().movement.is_some() {
        w.step();
    }
    let (sa, sb) = (w.unit(a).unwrap().strength, w.unit(b).unwrap().strength);
    steps(&mut w, DAY);
    assert_eq!(w.unit(a).unwrap().strength - sa, Fixed::from_int(5));
    assert_eq!(w.unit(b).unwrap().strength - sb, Fixed::from_int(2));
}

// ---- on_actions ----

#[test]
fn on_actions_fire_for_startup_monthly_war_and_elimination_with_diagnostics() {
    let ev = r#"{ "on_actions": {
      "on_startup": [ { "effect": "add_resource", "amount": "100" } ],
      "on_monthly": [ { "effect": "add_resource", "amount": "1000" } ],
      "on_war_declared": [ { "effect": "add_modifier", "id": "drill", "days": 5 } ],
      "on_realm_eliminated": [ { "effect": "add_resource", "amount": "1 / 0" } ]
    } }"#;
    let mut w = load(Some(MODIFIERS), Some(ev));
    assert_eq!(w.stockpile(AAA), Fixed::from_int(100), "on_startup はロード時に陣営ごと");
    assert_eq!(w.stockpile(DDD_REALM), Fixed::from_int(100));
    let startup = w.take_diagnostics();
    assert_eq!(startup.len(), 4);
    assert!(startup.iter().all(|d| d.source == "on_startup"));
    // 宣戦: 両方の陣営で 1 回ずつ (ID 昇順)。コマンドの結果のイベントに入る。
    let r = w.apply_command(SimCommand::DeclareWar { a: BBB, b: AAA }).unwrap();
    let added: Vec<RealmId> = r
        .events
        .iter()
        .filter_map(|e| match e {
            WorldEvent::ModifierAdded { realm, .. } => Some(*realm),
            _ => None,
        })
        .collect();
    assert_eq!(added, [AAA, BBB]);
    // 月初 (30 日の月なら 1 か月後) に on_monthly。
    let mut monthly = 0;
    for _ in 0..40 * DAY {
        if w.step().iter().any(|e| matches!(e, WorldEvent::MonthChanged { .. })) {
            monthly += 1;
            assert!(w.stockpile(AAA) >= Fixed::from_int(1000));
        }
    }
    assert_eq!(monthly, 1);
    // 脱落: CCC の唯一の州を AAA が取る → on_realm_eliminated の効果が失敗して診断に残る。
    war(&mut w, AAA, CCC);
    w.take_diagnostics();
    w.apply_command(SimCommand::SetController { province: p(7), realm: AAA }).unwrap();
    let ev = steps(&mut w, DAY);
    assert!(ev.iter().any(|e| matches!(e, WorldEvent::RealmEliminated { realm } if *realm == CCC)));
    assert!(ev.iter().any(|e| matches!(e, WorldEvent::ScriptEffectFailed { realm, source, .. }
        if *realm == CCC && source == "on_realm_eliminated")));
    let diags = w.take_diagnostics();
    let kinds: Vec<(&str, &str)> = diags.iter().map(|d| (d.kind.as_str(), d.source.as_str())).collect();
    assert!(kinds.contains(&("on_action", "on_realm_eliminated")), "{kinds:?}");
    assert!(kinds.contains(&("effect_failed", "on_realm_eliminated")), "{kinds:?}");
    let failed = diags.iter().find(|d| d.kind.as_str() == "effect_failed").unwrap();
    assert_eq!(failed.realm, "CCC");
    assert!(failed.reason.is_some());
    assert!(w.diagnostic_counts()["on_action:on_startup"] == 4);
    // JSON Lines の 1 行にできる。
    let line = serde_json::to_string(failed).unwrap();
    assert!(line.contains("\"kind\":\"effect_failed\""), "{line}");
}

const DDD_REALM: RealmId = RealmId(4);

#[test]
fn controller_changed_runs_for_old_then_new_controller_with_province_bound() {
    let ev = r#"{ "on_actions": { "on_province_controller_changed": [
        { "effect": "if", "limit": "province.controller == realm",
          "then": [ { "effect": "add_resource", "amount": "this.unit_count + 10" } ],
          "else": [ { "effect": "add_resource", "amount": "1" } ] } ] } }"#;
    let mut w = load(Some(MODIFIERS), Some(ev));
    w.take_diagnostics();
    w.apply_command(SimCommand::SetController { province: p(5), realm: AAA }).unwrap();
    assert_eq!(w.stockpile(AAA), Fixed::from_int(10), "新支配者");
    assert_eq!(w.stockpile(BBB), Fixed::from_int(1), "旧支配者");
    let d = w.take_diagnostics();
    let order: Vec<(&str, Option<u16>)> = d.iter().map(|x| (x.realm.as_str(), x.province)).collect();
    assert_eq!(order, [("BBB", Some(5)), ("AAA", Some(5))]);
}

#[test]
fn scenarios_without_on_actions_or_modifiers_keep_their_trajectory() {
    // events.json に on_actions が無ければ events の data_hash は変わらない (節を書かない)。
    let plain = r#"{ "events": [ { "id": "news", "title": "知らせ", "options": [ { "name": "了解" } ] } ] }"#;
    let w = load(None, Some(plain));
    let file: crate::scripted::EventsFile = serde_json::from_str(plain).unwrap();
    assert!(!String::from_utf8(serde_json::to_vec(&file).unwrap()).unwrap().contains("on_actions"));
    assert!(w.active_modifiers().is_empty());
}

// ---- 静的検証 ----

#[test]
fn static_validation_reports_unknown_ids_targets_resources_and_tags() {
    let bad = r#"{
      "modifiers": [
        { "id": "a", "effects": [ { "target": "unit_morale", "add": 1 } ] },
        { "id": "a", "effects": [ { "target": "resource_income", "resource": "gold", "add": 1 } ] },
        { "id": "b", "effects": [ { "target": "unit_speed", "resource": "main", "add": 1 } ] },
        { "id": "c", "effects": [ { "target": "unit_speed", "add": 1, "mult": 1 } ] },
        { "id": "Bad", "effects": [] }
      ],
      "province_tags": { "capital": ["nope"], "fortress": ["b"] },
      "bounds": { "speed": { "min": 1 }, "unit_attack": { "min": 2, "max": 1 } }
    }"#;
    let e = load_err(bad, None);
    for needle in [
        "未知の対象数値 `unit_morale`",
        "id が重複しています",
        "資源 `gold`",
        "resource を書けるのは",
        "add か mult のどちらか",
        "effects は 1 個以上",
        "英小文字で始まり",
        "修正値 `nope` は modifiers にありません",
        "タグ `fortress` を持つ州",
        "bounds: 未知の対象数値 `speed`",
        "min 2 が max 1",
    ] {
        assert!(e.contains(needle), "`{needle}` が無い:\n{e}");
    }
    // events.json の修正値の参照・days・未知のタグの式。
    let ev = r#"{ "on_actions": {
        "on_monthly": [ { "effect": "add_modifier", "id": "ghost" },
                        { "effect": "add_modifier", "id": "capital", "days": 0 } ],
        "on_province_controller_changed": [ { "effect": "if", "limit": "province.tag.fortress", "then": [] } ],
        "on_war_declared": [ { "effect": "if", "limit": "province.tag.capital", "then": [] } ] } }"#;
    let e = load_err(MODIFIERS, Some(ev));
    for needle in [
        "on_actions.on_monthly[0]: 修正値 `ghost` は modifiers.json にありません",
        "days は 1 以上",
        "tag.fortress",
        "on_actions.on_war_declared[0].limit",
    ] {
        assert!(e.contains(needle), "`{needle}` が無い:\n{e}");
    }
    // provinces.json の tags の形。
    let d = dir(SCENARIO, None, None);
    std::fs::write(d.join("data/provinces.json"), PROVINCES.replace("\"capital\"]", "\"Capital\"]")).unwrap();
    let e = World::load_from_dir(&*d).unwrap_err().to_string();
    assert!(e.contains("tag `Capital`"), "{e}");
}

#[test]
fn tag_and_has_modifier_names_are_reserved_for_custom_variables() {
    let d = dir(SCENARIO, None, None);
    std::fs::write(
        d.join("data/variables.json"),
        r#"{ "variables": [ { "name": "province.tag", "type": "fixed" } ] }"#,
    )
    .unwrap();
    let e = World::load_from_dir(&*d).unwrap_err().to_string();
    assert!(e.contains("予約されています"), "{e}");
}

#[test]
fn eliminated_or_unknown_realm_gets_no_contributions() {
    let w = load(Some(MODIFIERS), None);
    let t = income(ModifierKind::ResourceIncome);
    assert_eq!(w.modified_value(RealmId(0), t, Fixed::ONE), Fixed::ONE);
    assert_eq!(w.modified_value(CCC, t, Fixed::ONE), Fixed::ONE, "CCC はタグ州を持たない");
}

// ---- M5a Step 3 ----

#[test]
fn tag_and_modifier_names_survive_a_variables_file() {
    // `variables.json` があっても `province.tag.<tag>` と `realm.has_modifier.<id>` を式から引ける
    // (変数の読み込みで名前の表を作り直したときに消えていた)。
    let d = dir(SCENARIO, Some(MODIFIERS), Some(CAPITAL_EVENTS));
    std::fs::write(
        d.join("data/variables.json"),
        r#"{ "variables": [ { "name": "realm.morale", "type": "fixed", "access": "readwrite", "default": 1 } ] }"#,
    )
    .unwrap();
    let w = World::load_from_dir(d).unwrap_or_else(|e| panic!("{e}"));
    let eval = |src: &str, b| w.eval_expr(src, b).unwrap();
    assert_eq!(
        eval("province.tag.capital", crate::script::Bindings { province: Some(p(1)), ..Default::default() }),
        crate::script::Value::Bool(true)
    );
    assert_eq!(
        eval("realm.has_modifier.capital_lost", crate::script::Bindings::realm(BBB)),
        crate::script::Value::Bool(false)
    );
}

#[test]
fn free_land_count_excludes_provinces_with_battles() {
    let mut w = load(None, None);
    let free = |w: &World, r| w.eval_expr("realm.free_land_count", crate::script::Bindings::realm(r)).unwrap();
    assert_eq!(free(&w, BBB), crate::script::Value::Fixed(Fixed::from_int(3)));
    // AAA が BBB の P4 を攻めて戦闘が起きると、BBB の P4 は数えない。
    war(&mut w, AAA, BBB);
    spawn(&mut w, BBB, 4);
    let a = spawn(&mut w, AAA, 3);
    mv(&mut w, a, 4).unwrap();
    for _ in 0..DAY {
        w.step();
        if !w.battles().is_empty() {
            break;
        }
    }
    assert!(!w.battles().is_empty());
    assert_eq!(free(&w, BBB), crate::script::Value::Fixed(Fixed::from_int(2)));
    assert_eq!(free(&w, AAA), crate::script::Value::Fixed(Fixed::from_int(3)));
}
