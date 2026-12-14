//! M4d (部隊の種類・地形・複数資源) の単体テスト。`units_tests.rs` の帯状マップに定義ファイルを足して使う。
//!
//! ```text
//! P1 P2 P3 | P4 P5 P6 | P7 | P8   (AAA | BBB | CCC | DDD、陸 8。P9 海、P10 通行不可 (BBB 領))
//! ```

use crate::command::SimCommand;
use crate::console_parser::{parse_console_line, ConsoleAction};
use crate::fixed::Fixed;
use crate::script::{Bindings, Value};
use crate::test_support::{assert_save_load_trajectory_eq, TempDir};
use crate::types::{CommandError, LoadError, ParseError, RealmId, UnitId, WorldEvent};
use crate::units::tests::{apply, mv, p, war, write_strip, AAA, BBB};
use crate::world::World;
use crate::{ResourceId, UnitTypeId};

const DAY: u64 = 24;

fn f(n: i64) -> Fixed {
    Fixed::from_int(n)
}

fn fx(s: &str) -> Fixed {
    s.parse().unwrap()
}

const UNIT_TYPES: &str = r#"[
    {"id":"infantry","name":"歩兵","max_strength":100,"speed":500,"recruit_cost":10},
    {"id":"cavalry","name":"騎兵","max_strength":60,"speed":1000,"attack":1.5,"defense":0.5,
     "recruit_cost":{"main":8,"horses":4},"reinforce_cost_per_strength":{"main":0.5,"horses":0.1},
     "recruit_initial_strength":30,"ai_recruit_weight":3}]"#;

/// 既定の資源だけを使う版 (`resources.json` なしのテスト用)。
const UNIT_TYPES_MAIN: &str = r#"[
    {"id":"infantry","name":"歩兵","max_strength":100,"speed":500,"recruit_cost":10},
    {"id":"cavalry","name":"騎兵","max_strength":60,"speed":1000,"attack":1.5,"defense":0.5,"recruit_cost":8}]"#;

const RESOURCES: &str = r#"[
    {"id":"main","name":"金","initial":20,"max":200,"base_daily_income":1,"province_daily_income":0.5},
    {"id":"horses","name":"馬","initial":2,"max":50,"base_daily_income":0,"province_daily_income":0}]"#;

const TERRAINS: &str = r#"[
    {"id":"plains","name":"平地","defender_bonus":1,"move_cost":1},
    {"id":"hills","name":"丘陵","defender_bonus":3,"move_cost":2}]"#;

/// 帯状マップに `data/<name>` を書き足し、`provinces.json` の県 `id` に `extra` (JSON の断片) を足す。
struct Strip {
    dir: TempDir,
}

impl Strip {
    fn new(scenario: Option<&str>, units: Option<&str>) -> Self {
        Self { dir: write_strip(scenario, units) }
    }

    fn file(self, name: &str, body: &str) -> Self {
        std::fs::write(self.dir.join("data").join(name), body).unwrap();
        self
    }

    fn province(self, id: u16, extra: &str) -> Self {
        let path = self.dir.join("data/provinces.json");
        let text = std::fs::read_to_string(&path).unwrap();
        let key = format!(r#""state_id":{}}}"#, state_of(id));
        let needle = format!(r#"{{"id":{id},"#);
        let start = text.find(&needle).unwrap();
        let end = start + text[start..].find(&key).unwrap() + key.len() - 1;
        let new = format!("{},{extra}{}", &text[..end], &text[end..]);
        std::fs::write(&path, new).unwrap();
        self
    }

    fn load(self) -> Result<World, LoadError> {
        World::load_from_dir(&*self.dir)
    }

    fn world(self) -> World {
        self.load().unwrap_or_else(|e| panic!("{e}"))
    }
}

fn state_of(id: u16) -> u16 {
    match id {
        1..=3 => 1,
        4..=6 | 10 => 2,
        7 => 3,
        _ => 4,
    }
}

fn steps(w: &mut World, n: u64) -> Vec<WorldEvent> {
    let mut out = Vec::new();
    for _ in 0..n {
        out.extend(w.step());
    }
    out
}

fn recruit(w: &mut World, owner: RealmId, at: u16, ty: Option<&str>) -> Result<Vec<WorldEvent>, CommandError> {
    w.apply_command(SimCommand::RecruitUnit { owner, province: p(at), unit_type: ty.map(str::to_string) })
        .map(|r| r.events)
}

fn catalog_err(s: Strip) -> String {
    match s.load() {
        Err(LoadError::Catalog { reason, .. }) => reason,
        Err(e) => panic!("想定外のエラー: {e}"),
        Ok(_) => panic!("ロードに成功してしまった"),
    }
}

// ---- 定義ファイルが無いとき (M4c 互換) ----

#[test]
fn without_catalog_files_one_default_type_and_resource_exist() {
    let w = Strip::new(None, None).world();
    assert_eq!(w.catalog.unit_types.len(), 1);
    assert_eq!(w.catalog.unit_types[0].id, "infantry");
    assert_eq!(w.catalog.resources.len(), 1);
    assert!(w.catalog.terrains.is_empty());
    assert!(w.catalog.uniform_types());
    assert!(w.catalog.canonical_bytes().is_none());
    assert_eq!(w.province_defender_bonus(p(4)), w.scenario().rules.defender_bonus());
    assert!(w.province_terrain(p(4)).is_none());
}

#[test]
fn catalog_files_change_data_hash_only_when_present() {
    let a = Strip::new(None, None).world();
    let b = Strip::new(None, None).world();
    assert_eq!(a.data_hash(), b.data_hash());
    let c = Strip::new(None, None).file("terrains.json", TERRAINS).world();
    assert_ne!(a.data_hash(), c.data_hash());
    // 地形を県に付けると、さらに変わる。
    let d = Strip::new(None, None).file("terrains.json", TERRAINS).province(4, r#""terrain":"hills""#).world();
    assert_ne!(c.data_hash(), d.data_hash());
}

// ---- 検証 ----

#[test]
fn catalog_validation_rejects_bad_definitions() {
    let bad_id = catalog_err(Strip::new(None, None).file("terrains.json", r#"[{"id":"Hills"}]"#));
    assert!(bad_id.contains("Hills"), "{bad_id}");
    let dup = catalog_err(Strip::new(None, None).file("terrains.json", r#"[{"id":"hills"},{"id":"hills"}]"#));
    assert!(dup.contains("重複"), "{dup}");
    let mc = catalog_err(Strip::new(None, None).file("terrains.json", r#"[{"id":"hills","move_cost":0}]"#));
    assert!(mc.contains("move_cost"), "{mc}");
    let atk = catalog_err(Strip::new(None, None).file("unit_types.json", r#"[{"id":"tank","attack":0}]"#));
    assert!(atk.contains("attack"), "{atk}");
    let init = catalog_err(Strip::new(None, None).file(
        "unit_types.json",
        r#"[{"id":"tank","max_strength":50,"recruit_initial_strength":60}]"#,
    ));
    assert!(init.contains("recruit_initial_strength"), "{init}");
    // 宣言していない資源への費用。
    let unknown_res = Strip::new(None, None)
        .file("unit_types.json", r#"[{"id":"tank","recruit_cost":{"oil":3}}]"#)
        .load();
    assert!(unknown_res.is_err());
    // 未知のフィールド (タイプミス) はエラー。
    let typo = Strip::new(None, None).file("terrains.json", r#"[{"id":"hills","defense_bonus":2}]"#).load();
    assert!(typo.is_err());
}

#[test]
fn unknown_terrain_type_or_resource_in_scenario_data_is_a_load_error() {
    assert!(Strip::new(None, None).province(4, r#""terrain":"swamp""#).load().is_err());
    assert!(Strip::new(None, None)
        .file("terrains.json", TERRAINS)
        .province(4, r#""terrain":"swamp""#)
        .load()
        .is_err());
    assert!(Strip::new(None, Some(r#"[{"owner":"AAA","province":1,"type":"tank"}]"#)).load().is_err());
    assert!(Strip::new(None, None)
        .file("resources.json", RESOURCES)
        .province(1, r#""production":{"oil":1}"#)
        .load()
        .is_err());
}

// ---- 部隊の種類 ----

#[test]
fn initial_units_and_spawn_take_a_type_and_its_max_strength() {
    let units = r#"[{"owner":"AAA","province":1,"type":"cavalry"},{"owner":"AAA","province":2}]"#;
    let mut w = Strip::new(None, Some(units)).file("unit_types.json", UNIT_TYPES_MAIN).world();
    assert!(!w.catalog.uniform_types());
    let cav = w.unit(UnitId(1)).unwrap();
    assert_eq!(cav.unit_type, UnitTypeId(1));
    assert_eq!(cav.strength, f(60));
    assert_eq!(w.unit(UnitId(2)).unwrap().unit_type, UnitTypeId(0));
    apply(&mut w, SimCommand::SpawnUnit { owner: BBB, province: p(4), unit_type: Some("cavalry".into()) });
    assert_eq!(w.units().last().unwrap().strength, f(60));
    let err = w
        .apply_command(SimCommand::SpawnUnit { owner: BBB, province: p(4), unit_type: Some("tank".into()) })
        .unwrap_err();
    assert!(matches!(err, CommandError::UnknownUnitType(ref t) if t == "tank"));
    // 兵力の上限を超える設定はできない。
    assert!(w.apply_command(SimCommand::SetStrength { unit: UnitId(1), strength: f(61) }).is_err());
}

#[test]
fn faster_unit_type_arrives_sooner() {
    let units = r#"[{"owner":"AAA","province":1},{"owner":"AAA","province":1,"type":"cavalry"}]"#;
    let mut w = Strip::new(None, Some(units)).file("unit_types.json", UNIT_TYPES_MAIN).world();
    mv(&mut w, UnitId(1), 3).unwrap();
    mv(&mut w, UnitId(2), 3).unwrap();
    let slow = w.unit_eta_ticks(UnitId(1)).unwrap();
    let fast = w.unit_eta_ticks(UnitId(2)).unwrap();
    assert!(fast < slow, "fast={fast} slow={slow}");
}

#[test]
fn attack_multiplier_changes_battle_losses() {
    // 同じ兵力 60 同士。攻撃側が騎兵 (攻撃 1.5) のときと歩兵 (1.0) のときで守備側の損害を比べる。
    let run = |attacker_type: &str| {
        let units = format!(
            r#"[{{"owner":"AAA","province":3,"strength":60,"type":"{attacker_type}"}},
               {{"owner":"BBB","province":4,"strength":60}}]"#
        );
        let mut w = Strip::new(None, Some(&units)).file("unit_types.json", UNIT_TYPES_MAIN).world();
        war(&mut w, AAA, BBB);
        mv(&mut w, UnitId(1), 4).unwrap();
        steps(&mut w, 2 * DAY);
        w.unit(UnitId(2)).map_or(Fixed::ZERO, |u| u.strength)
    };
    let vs_cav = run("cavalry");
    let vs_inf = run("infantry");
    assert!(vs_cav < vs_inf, "cavalry={vs_cav} infantry={vs_inf}");
}

// ---- 地形 ----

#[test]
fn terrain_defender_bonus_reduces_defender_losses() {
    let run = |terrain: &str| {
        let units = r#"[{"owner":"AAA","province":3},{"owner":"BBB","province":4}]"#;
        let mut w = Strip::new(None, Some(units))
            .file("terrains.json", TERRAINS)
            .province(4, &format!(r#""terrain":"{terrain}""#))
            .world();
        war(&mut w, AAA, BBB);
        mv(&mut w, UnitId(1), 4).unwrap();
        steps(&mut w, 2 * DAY);
        w.unit(UnitId(2)).map_or(Fixed::ZERO, |u| u.strength)
    };
    let hills = run("hills");
    let plains = run("plains");
    assert!(hills > plains, "hills={hills} plains={plains}");
}

#[test]
fn terrain_is_reported_and_move_cost_slows_entry() {
    let units = r#"[{"owner":"AAA","province":3}]"#;
    let plain = Strip::new(None, Some(units)).file("terrains.json", TERRAINS).world();
    let mut w = Strip::new(None, Some(units)).file("terrains.json", TERRAINS).province(4, r#""terrain":"hills""#).world();
    assert_eq!(w.province_terrain(p(4)).unwrap().name, "丘陵");
    assert_eq!(w.province_defender_bonus(p(4)), f(3));
    assert_eq!(w.province_defender_bonus(p(5)), w.scenario().rules.defender_bonus());
    let mut plain = plain;
    war(&mut plain, AAA, BBB);
    war(&mut w, AAA, BBB);
    mv(&mut plain, UnitId(1), 4).unwrap();
    mv(&mut w, UnitId(1), 4).unwrap();
    assert!(w.unit_eta_ticks(UnitId(1)).unwrap() > plain.unit_eta_ticks(UnitId(1)).unwrap());
}

#[test]
fn attack_bonus_folds_terrain_and_type_multipliers() {
    let units = r#"[{"owner":"AAA","province":3,"type":"cavalry"},{"owner":"BBB","province":4}]"#;
    let w = Strip::new(None, Some(units))
        .file("unit_types.json", UNIT_TYPES_MAIN)
        .file("terrains.json", TERRAINS)
        .province(4, r#""terrain":"hills""#)
        .world();
    // 実効補正 = 地形 3 × 守備の防御 1 ÷ 攻撃の攻撃 1.5 = 2。
    assert_eq!(w.attack_bonus(p(4), &[UnitId(1)], &[UnitId(2)]), f(2));
    let need = crate::required_attack_strength_with(f(100), f(2));
    assert_eq!(need, crate::required_attack_strength_with(f(100), w.attack_bonus(p(4), &[UnitId(1)], &[UnitId(2)])));
    assert!(need > f(141) && need <= f(142), "{need}");
}

// ---- 複数資源 ----

fn eco_world(units: Option<&str>) -> World {
    Strip::new(Some(r#"{ "rules": { "unit_speed": 500 } }"#), units)
        .file("unit_types.json", UNIT_TYPES)
        .file("resources.json", RESOURCES)
        .province(2, r#""production":{"horses":1.5}"#)
        .world()
}

#[test]
fn resources_json_enables_economy_with_per_resource_income() {
    let mut w = eco_world(None);
    assert!(w.resources_enabled());
    let horses = w.catalog.resource_by_id("horses").unwrap();
    assert_eq!(horses, ResourceId(1));
    assert_eq!(w.stockpile(AAA), f(20));
    assert_eq!(w.stockpile_of(AAA, horses), f(2));
    // 金: 1 + 0.5 × 3 県。馬: P2 の production 1.5 だけ。
    assert_eq!(w.daily_income(AAA), fx("2.5"));
    assert_eq!(w.daily_income_of(AAA, horses), fx("1.5"));
    assert_eq!(w.daily_income_of(BBB, horses), Fixed::ZERO);
    assert_eq!(w.province_daily_yield(p(2)), vec![fx("0.5"), fx("1.5")]);
    steps(&mut w, 2 * DAY);
    assert_eq!(w.stockpile(AAA), f(25));
    assert_eq!(w.stockpile_of(AAA, horses), f(5));
}

#[test]
fn recruit_pays_every_resource_and_reports_the_missing_one() {
    let mut w = eco_world(None);
    let horses = ResourceId(1);
    // 馬 2 < 4 なので騎兵は編成できない。歩兵 (金 10) はできる。
    let err = recruit(&mut w, AAA, 1, Some("cavalry")).unwrap_err();
    match err {
        CommandError::InsufficientResource { resource, need, have, .. } => {
            assert_eq!(resource, "horses");
            assert_eq!(need, f(4));
            assert_eq!(have, f(2));
        }
        e => panic!("想定外のエラー: {e}"),
    }
    assert!(w.check_recruit_of(AAA, p(1), UnitTypeId(1)).is_err());
    recruit(&mut w, AAA, 1, None).unwrap();
    assert_eq!(w.stockpile(AAA), f(10));
    assert_eq!(w.units().last().unwrap().unit_type, UnitTypeId(0));
    steps(&mut w, 2 * DAY);
    recruit(&mut w, AAA, 1, Some("cavalry")).unwrap();
    assert_eq!(w.stockpile(AAA), f(7));
    assert_eq!(w.stockpile_of(AAA, horses), f(1));
    let cav = w.units().last().unwrap();
    assert_eq!(cav.unit_type, UnitTypeId(1));
    assert_eq!(cav.strength, f(30));
}

#[test]
fn reinforcement_uses_the_unit_types_costs_and_max() {
    let units = r#"[{"owner":"AAA","province":1,"type":"cavalry","strength":40}]"#;
    let mut w = eco_world(Some(units));
    steps(&mut w, 3 * DAY);
    let s = w.unit(UnitId(1)).unwrap().strength;
    assert!(s > f(40) && s <= f(60), "{s}");
    steps(&mut w, 20 * DAY);
    assert_eq!(w.unit(UnitId(1)).unwrap().strength, f(60));
}

#[test]
fn state_hash_sees_extra_stockpiles_and_save_load_keeps_them() {
    let mut a = eco_world(None);
    let b = eco_world(None);
    assert_eq!(a.state_hash(), b.state_hash());
    steps(&mut a, DAY);
    let mut c = b.clone();
    steps(&mut c, DAY);
    assert_eq!(a.state_hash(), c.state_hash());
    // 馬の備蓄だけを変えたクローンはハッシュが変わる。
    let mut d = c.clone();
    d.extra_stockpiles[1][0] += Fixed::ONE;
    assert_ne!(c.state_hash(), d.state_hash());

    let units = r#"[{"owner":"AAA","province":3,"type":"cavalry"},{"owner":"BBB","province":4}]"#;
    let w = Strip::new(Some(r#"{ "rules": { "unit_speed": 500 } }"#), Some(units))
        .file("unit_types.json", UNIT_TYPES)
        .file("resources.json", RESOURCES)
        .file("terrains.json", TERRAINS)
        .province(4, r#""terrain":"hills""#)
        .province(2, r#""production":{"horses":1.5}"#)
        .world();
    let events = assert_save_load_trajectory_eq(
        &w,
        |w| {
            war(w, AAA, BBB);
            mv(w, UnitId(1), 4).unwrap();
            let _ = w.apply_command(SimCommand::RecruitUnit { owner: AAA, province: p(1), unit_type: Some("cavalry".into()) });
        },
        DAY / 2,
        3 * DAY,
    );
    assert!(events.iter().any(|e| matches!(e, WorldEvent::DayChanged { .. })));
}

#[test]
fn save_rejects_strength_over_the_types_max() {
    let units = r#"[{"owner":"AAA","province":1,"type":"cavalry"}]"#;
    let w = Strip::new(None, Some(units)).file("unit_types.json", UNIT_TYPES_MAIN).world();
    let mut save = w.to_save();
    let json = save.to_json_pretty();
    assert!(json.contains("cavalry") || json.contains("\"unit_type\""), "種類がセーブに残る");
    save.units[0].strength = f(70);
    let mut other = w.clone();
    assert!(other.apply_save(&save).is_err());
}

// ---- コンソール・スクリプト ----

#[test]
fn console_recruit_and_spawn_take_an_optional_type() {
    let w = eco_world(None);
    match parse_console_line(&w, "recruit AAA 1 Cavalry").unwrap() {
        ConsoleAction::Sim(SimCommand::RecruitUnit { unit_type, .. }) => assert_eq!(unit_type.as_deref(), Some("cavalry")),
        other => panic!("{other:?}"),
    }
    match parse_console_line(&w, "spawn AAA 1").unwrap() {
        ConsoleAction::Sim(SimCommand::SpawnUnit { unit_type, .. }) => assert_eq!(unit_type, None),
        other => panic!("{other:?}"),
    }
    assert!(matches!(parse_console_line(&w, "recruit AAA 1 tank"), Err(ParseError::UnknownUnitType(t)) if t == "tank"));
}

#[test]
fn script_reads_resources_types_and_terrain() {
    let units = r#"[{"owner":"AAA","province":4,"type":"cavalry"}]"#;
    let w = Strip::new(None, Some(units))
        .file("unit_types.json", UNIT_TYPES)
        .file("resources.json", RESOURCES)
        .file("terrains.json", TERRAINS)
        .province(4, r#""terrain":"hills""#)
        .world();
    let ev = |src: &str, b: Bindings| w.eval_expr(src, b).unwrap_or_else(|e| panic!("{src}: {e}"));
    assert_eq!(ev("realm.resource.horses", Bindings::realm(AAA)), Value::Fixed(f(2)));
    assert_eq!(ev("sum(units, unit.attack)", Bindings::default()), Value::Fixed(fx("1.5")));
    assert_eq!(ev("sum(units, unit.max_strength)", Bindings::default()), Value::Fixed(f(60)));
    assert_eq!(ev("sum(units, unit.speed)", Bindings::default()), Value::Fixed(f(1000)));
    assert_eq!(ev("sum(units, unit.defense)", Bindings::default()), Value::Fixed(fx("0.5")));
    let b = Bindings { province: Some(p(4)), ..Bindings::default() };
    assert_eq!(ev("province.defender_bonus", b), Value::Fixed(f(3)));
}

// ---- マップ画像の名前 ----

#[test]
fn generic_map_file_name_is_accepted() {
    let s = Strip::new(None, None);
    std::fs::rename(s.dir.join("map/japan_provinces.png"), s.dir.join("map/provinces.png")).unwrap();
    let w = s.world();
    assert!(w.province(p(8)).is_some());
}
