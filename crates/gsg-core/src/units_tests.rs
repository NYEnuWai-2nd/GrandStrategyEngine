//! `units.rs` の単体テスト (帯状の合成マップを使う)。

use crate::command::SimCommand;
use crate::fixed::Fixed;
use crate::replay::{ReplayLog, ReplayRecorder};
use crate::types::{
    CommandError, LoadError, MapMode, MoveBlockReason, MoveCancelReason, ProvinceId, RealmId,
    UnitId, WorldEvent,
};
use crate::world::World;

pub(crate) const AAA: RealmId = RealmId(1);
pub(crate) const BBB: RealmId = RealmId(2);
pub(crate) const CCC: RealmId = RealmId(3);
pub(crate) const DDD: RealmId = RealmId(4);

pub(crate) fn p(id: u16) -> ProvinceId {
    ProvinceId(id)
}

/// 8x2 の帯状マップ。
///
/// ```text
/// 行0: P1 P2 P3 | P4 P5 P6 | P7 | P8      (AAA: P1-P3, BBB: P4-P6, CCC: P7, DDD: P8)
/// 行1: P9 (海) x4          | P10 (通行不可, BBB 領) x4
/// ```
/// 横に隣り合う陸の辺コストは 1250 (UV 距離 1/8 × 10000)。
/// 既定の `rules.unit_speed = 500` では 1 辺目は 3 tick (余り 250)、2 辺目は 2 tick で渡れる。
pub(crate) fn write_strip(scenario: Option<&str>, units: Option<&str>) -> crate::test_support::TempDir {
    let dir = crate::test_support::TempDir::new("gsg_units_test");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::create_dir_all(dir.join("map")).unwrap();
    let w = |f: &str, t: &str| std::fs::write(dir.join(f), t).unwrap();
    w(
        "data/realms.json",
        r#"[{"tag":"AAA","name":"Alpha","color":[200,0,0]},
            {"tag":"BBB","name":"Beta","color":[0,200,0]},
            {"tag":"CCC","name":"Gamma","color":[0,0,200]},
            {"tag":"DDD","name":"Delta","color":[200,200,0]}]"#,
    );
    w(
        "data/states.json",
        r#"[{"id":1,"name":"S1","owner":"AAA","color":[10,10,10]},
            {"id":2,"name":"S2","owner":"BBB","color":[20,20,20]},
            {"id":3,"name":"S3","owner":"CCC","color":[30,30,30]},
            {"id":4,"name":"S4","owner":"DDD","color":[40,40,40]}]"#,
    );
    w(
        "data/provinces.json",
        r#"{"sea_rgb":[0,0,255],"provinces":[
            {"id":1,"name":"P1","rgb":[1,1,1],"state_id":1},
            {"id":2,"name":"P2","rgb":[2,2,2],"state_id":1},
            {"id":3,"name":"P3","rgb":[3,3,3],"state_id":1},
            {"id":4,"name":"P4","rgb":[4,4,4],"state_id":2},
            {"id":5,"name":"P5","rgb":[5,5,5],"state_id":2},
            {"id":6,"name":"P6","rgb":[6,6,6],"state_id":2},
            {"id":7,"name":"P7","rgb":[7,7,7],"state_id":3},
            {"id":8,"name":"P8","rgb":[8,8,8],"state_id":4},
            {"id":9,"name":"Sea","rgb":[9,9,9],"kind":"sea"},
            {"id":10,"name":"Alps","rgb":[10,10,10],"kind":"impassable","state_id":2}]}"#,
    );
    w(
        "data/scenario.json",
        scenario.unwrap_or(r#"{ "rules": { "unit_speed": 500 } }"#),
    );
    if let Some(units) = units {
        w("data/units.json", units);
    }
    let mut img = image::RgbImage::new(8, 2);
    for x in 0..8u8 {
        img.put_pixel(u32::from(x), 0, image::Rgb([x + 1; 3]));
        let below = if x < 4 { 9 } else { 10 };
        img.put_pixel(u32::from(x), 1, image::Rgb([below; 3]));
    }
    img.save(dir.join("map/japan_provinces.png")).unwrap();
    dir
}

pub(crate) fn strip() -> World {
    World::load_from_dir(write_strip(None, None)).unwrap()
}

pub(crate) fn load(scenario: Option<&str>, units: Option<&str>) -> World {
    World::load_from_dir(write_strip(scenario, units)).unwrap()
}

pub(crate) fn apply(w: &mut World, cmd: SimCommand) -> Vec<WorldEvent> {
    w.apply_command(cmd).unwrap().events
}

pub(crate) fn spawn(w: &mut World, owner: RealmId, at: u16) -> UnitId {
    apply(w, SimCommand::SpawnUnit { owner, province: p(at), unit_type: None });
    w.units().last().unwrap().id
}

pub(crate) fn mv(w: &mut World, unit: UnitId, to: u16) -> Result<Vec<WorldEvent>, CommandError> {
    w.apply_command(SimCommand::MoveUnit { unit, to: p(to) })
        .map(|r| r.events)
}

pub(crate) fn war(w: &mut World, a: RealmId, b: RealmId) {
    apply(w, SimCommand::DeclareWar { a, b });
}

pub(crate) fn set_parent(w: &mut World, realm: RealmId, parent: Option<RealmId>) -> Vec<WorldEvent> {
    apply(w, SimCommand::SetParent { realm, parent })
}

pub(crate) fn loc(w: &World, unit: UnitId) -> ProvinceId {
    w.unit(unit).unwrap().location
}

pub(crate) fn moving(w: &World, unit: UnitId) -> bool {
    w.unit(unit).unwrap().movement.is_some()
}

pub(crate) fn progress(w: &World, unit: UnitId) -> Fixed {
    w.unit(unit).unwrap().movement.as_ref().unwrap().progress
}

pub(crate) fn controller(w: &World, id: u16) -> RealmId {
    w.provinces[usize::from(id)].controller.unwrap()
}

/// 国家モードで占領斜線 (alpha) が出ているプロヴィンス。
fn hatched(w: &World) -> Vec<u16> {
    let lut = w.build_primary_lut(MapMode::Country);
    w.provinces
        .iter()
        .filter(|pr| lut[usize::from(pr.id.0) * 4 + 3] != 0)
        .map(|pr| pr.id.0)
        .collect()
}

pub(crate) fn step_until_idle(w: &mut World, max: u32) -> Vec<WorldEvent> {
    let mut events = Vec::new();
    for _ in 0..max {
        if w.units().iter().all(|u| u.movement.is_none()) {
            break;
        }
        events.extend(w.step());
    }
    events
}

fn cancelled(unit: UnitId, reason: MoveCancelReason) -> WorldEvent {
    WorldEvent::UnitMoveCancelled { unit, reason }
}

#[test]
fn edge_cost_of_fixture_is_as_documented() {
    let w = strip();
    let e = w
        .adjacency()
        .neighbors(p(1))
        .iter()
        .find(|e| e.to == p(2))
        .unwrap();
    assert_eq!(e.cost, 1250);
    assert_eq!(w.scenario().rules.unit_speed(), Fixed::from_int(500));
}

#[test]
fn spawn_ids_are_monotonic_and_never_reused() {
    let mut w = strip();
    assert!(w.units().is_empty());
    assert_eq!(w.next_unit_id(), 1);
    let a = spawn(&mut w, AAA, 1);
    let b = spawn(&mut w, BBB, 4);
    assert_eq!((a, b), (UnitId(1), UnitId(2)));
    let ev = apply(&mut w, SimCommand::DisbandUnit { unit: b });
    assert_eq!(ev, vec![WorldEvent::UnitDisbanded { unit: b }]);
    let c = spawn(&mut w, CCC, 7);
    assert_eq!(c, UnitId(3), "解散した ID は再利用しない");
    let ids: Vec<u32> = w.units().iter().map(|u| u.id.0).collect();
    assert_eq!(ids, vec![1, 3]);
    assert!(w.unit(b).is_none());
    assert_eq!(w.units_at(p(1)).count(), 1);
    // 中立国の領土にも置ける (陸地であればよい)。units_at は ID 昇順。
    let d = spawn(&mut w, AAA, 7);
    let at7: Vec<UnitId> = w.units_at(p(7)).map(|u| u.id).collect();
    assert_eq!(at7, vec![c, d]);
}

#[test]
fn command_validation_errors_leave_world_unchanged() {
    use SimCommand::*;
    let mut w = strip();
    let u = spawn(&mut w, AAA, 1);
    set_parent(&mut w, DDD, Some(AAA));
    war(&mut w, AAA, BBB);
    let before = format!("{w:?}");
    let err = |w: &mut World, cmd| w.apply_command(cmd).unwrap_err();

    let e = err(&mut w, SpawnUnit { owner: AAA, province: p(9), unit_type: None });
    assert!(matches!(e, CommandError::NonLandProvince { .. }), "{e}");
    let e = err(&mut w, SpawnUnit { owner: AAA, province: p(10), unit_type: None });
    assert!(matches!(e, CommandError::NonLandProvince { .. }), "{e}");
    let e = err(&mut w, SpawnUnit { owner: AAA, province: p(0), unit_type: None });
    assert!(matches!(e, CommandError::ReservedProvince), "{e}");
    let e = err(&mut w, SpawnUnit { owner: AAA, province: p(99), unit_type: None });
    assert!(matches!(e, CommandError::UnknownProvince(_)), "{e}");
    let e = err(&mut w, SpawnUnit { owner: RealmId(0), province: p(1), unit_type: None });
    assert!(matches!(e, CommandError::ReservedRealm), "{e}");
    let e = err(&mut w, SpawnUnit { owner: RealmId(9), province: p(1), unit_type: None });
    assert!(matches!(e, CommandError::UnknownRealm(_)), "{e}");
    let e = err(&mut w, DisbandUnit { unit: UnitId(9) });
    assert!(matches!(e, CommandError::UnknownUnit(UnitId(9))), "{e}");
    let e = err(&mut w, StopUnit { unit: UnitId(0) });
    assert!(matches!(e, CommandError::UnknownUnit(_)), "{e}");
    let e = err(&mut w, MoveUnit { unit: UnitId(9), to: p(2) });
    assert!(matches!(e, CommandError::UnknownUnit(_)), "{e}");
    let e = err(&mut w, MoveUnit { unit: u, to: p(0) });
    assert!(matches!(e, CommandError::ReservedProvince), "{e}");
    let e = err(&mut w, MoveUnit { unit: u, to: p(99) });
    assert!(matches!(e, CommandError::UnknownProvince(_)), "{e}");
    // 海・通行不可・中立国 (CCC) へは経路なし。
    for to in [9, 10, 7] {
        let e = err(&mut w, MoveUnit { unit: u, to: p(to) });
        assert!(matches!(e, CommandError::NoPath { .. }), "{to}: {e}");
    }
    // DDD は AAA の傀儡 → 同じ陣営。
    let e = err(&mut w, DeclareWar { a: AAA, b: DDD });
    assert!(matches!(e, CommandError::SameSide { .. }), "{e}");
    let e = err(&mut w, DeclareWar { a: AAA, b: AAA });
    assert!(matches!(e, CommandError::SameSide { .. }), "{e}");
    let e = err(&mut w, DeclareWar { a: DDD, b: BBB });
    assert!(matches!(e, CommandError::AlreadyAtWar { a: AAA, b: BBB }), "{e}");
    let e = err(&mut w, DeclareWar { a: RealmId(0), b: BBB });
    assert!(matches!(e, CommandError::ReservedRealm), "{e}");
    let e = err(&mut w, MakePeace { a: AAA, b: CCC, terms: Default::default() });
    assert!(matches!(e, CommandError::NotAtWar { .. }), "{e}");
    let e = err(&mut w, MakePeace { a: AAA, b: DDD, terms: Default::default() });
    assert!(matches!(e, CommandError::SameSide { .. }), "{e}");
    assert_eq!(format!("{w:?}"), before, "失敗したコマンドは World を変更しない");
}

#[test]
fn wars_are_normalized_to_top_realms() {
    let mut w = strip();
    set_parent(&mut w, DDD, Some(BBB));
    let ev = apply(&mut w, SimCommand::DeclareWar { a: DDD, b: AAA });
    assert_eq!(ev, vec![WorldEvent::WarDeclared { a: AAA, b: BBB }]);
    let wars: Vec<_> = w.wars().iter().copied().collect();
    assert_eq!(wars, vec![(AAA, BBB)]);
    assert!(w.at_war(AAA, BBB) && w.at_war(BBB, AAA));
    assert!(w.at_war(AAA, DDD) && w.at_war(DDD, AAA));
    assert!(!w.at_war(AAA, CCC) && !w.at_war(BBB, DDD) && !w.at_war(AAA, AAA));
}

#[test]
fn can_enter_conditions() {
    let mut w = strip();
    set_parent(&mut w, DDD, Some(AAA));
    // 自国・同陣営 (傀儡 DDD の領土 P8) は可。中立・海・通行不可・0・範囲外は不可。
    assert!(w.can_enter(AAA, p(1)));
    assert!(w.can_enter(AAA, p(8)));
    assert!(w.can_enter(DDD, p(1)), "傀儡は宗主の領土に入れる");
    assert!(!w.can_enter(AAA, p(4)), "戦争していない BBB は中立");
    assert!(!w.can_enter(AAA, p(7)));
    assert!(!w.can_enter(AAA, p(9)));
    assert!(!w.can_enter(BBB, p(10)), "自国領でも通行不可プロヴィンスには入れない");
    assert!(!w.can_enter(AAA, p(0)));
    assert!(!w.can_enter(AAA, p(99)));
    // 戦争中なら敵の領土に入れる。傀儡 DDD も陣営として参戦扱い。
    war(&mut w, AAA, BBB);
    assert!(w.can_enter(AAA, p(4)));
    assert!(w.can_enter(DDD, p(5)));
    assert!(w.can_enter(BBB, p(8)));
    assert!(!w.can_enter(AAA, p(7)));
    // 判定は controller で行う: BBB が占領した AAA 領 P3 には AAA も BBB も入れる。
    w.provinces[3].controller = Some(BBB);
    assert!(w.can_enter(AAA, p(3)) && w.can_enter(BBB, p(3)));
    // 戦争していない CCC が占領中の AAA 領には AAA も入れない。
    w.provinces[2].controller = Some(CCC);
    assert!(!w.can_enter(AAA, p(2)));
}

#[test]
fn one_province_per_tick_and_progress_carries_over() {
    let mut w = strip();
    let u = spawn(&mut w, AAA, 1);
    let ev = mv(&mut w, u, 3).unwrap();
    assert_eq!(
        ev,
        vec![WorldEvent::UnitMoveOrdered { unit: u, to: p(3), steps: 2 }]
    );
    assert_eq!(
        w.unit(u).unwrap().movement.as_ref().unwrap().path,
        vec![p(2), p(3)]
    );

    // 1 辺目: 500, 1000 では届かず、3 tick 目 (1500 >= 1250) で移動し余り 250。
    let moved = |ev: &[WorldEvent]| ev.iter().any(|e| matches!(e, WorldEvent::UnitMoved { .. }));
    assert!(!moved(&w.step()));
    assert!(!moved(&w.step()));
    assert_eq!(loc(&w, u), p(1));
    let ev = w.step();
    assert!(ev.contains(&WorldEvent::UnitMoved { unit: u, from: p(1), to: p(2) }));
    assert_eq!(loc(&w, u), p(2));
    assert_eq!(progress(&w, u), Fixed::from_int(250));
    // 2 辺目: 750, 1250 → 余りの持ち越しで 2 tick で到着。
    assert!(!moved(&w.step()));
    let ev = w.step();
    assert!(ev.contains(&WorldEvent::UnitMoved { unit: u, from: p(2), to: p(3) }));
    assert!(ev.contains(&WorldEvent::UnitArrived { unit: u, at: p(3) }));
    assert!(!moving(&w, u));
    assert_eq!(w.clock().tick, 5);

    // 速度が辺コストより大きくても 1 tick に 1 プロヴィンスまで。
    let mut fast = load(Some(r#"{ "rules": { "unit_speed": 5000 } }"#), None);
    let u = spawn(&mut fast, AAA, 1);
    mv(&mut fast, u, 3).unwrap();
    fast.step();
    assert_eq!(loc(&fast, u), p(2));
    assert_eq!(progress(&fast, u), Fixed::from_int(3750));
    fast.step();
    assert_eq!(loc(&fast, u), p(3));
}

#[test]
fn move_to_current_location_and_stop_cancel_movement() {
    let mut w = strip();
    let u = spawn(&mut w, AAA, 1);
    mv(&mut w, u, 3).unwrap();
    w.step();
    // 次の行き先が同じ再命令は進捗を引き継ぐ。
    mv(&mut w, u, 2).unwrap();
    assert_eq!(progress(&w, u), Fixed::from_int(500));
    let ev = mv(&mut w, u, 1).unwrap();
    assert_eq!(ev, vec![cancelled(u, MoveCancelReason::Ordered)]);
    assert!(!moving(&w, u));
    assert!(mv(&mut w, u, 1).unwrap().is_empty(), "停止中に現在地を指定しても変化なし");
    mv(&mut w, u, 3).unwrap();
    let ev = apply(&mut w, SimCommand::StopUnit { unit: u });
    assert_eq!(ev, vec![cancelled(u, MoveCancelReason::Ordered)]);
    assert!(apply(&mut w, SimCommand::StopUnit { unit: u }).is_empty());
}

#[test]
fn hostile_unit_starts_battle_but_non_hostile_does_not() {
    // M3c: 敵対ユニットのいるプロヴィンスへ進もうとすると (止まる代わりに) 戦闘になる。
    let mut w = strip();
    war(&mut w, AAA, BBB);
    let a = spawn(&mut w, AAA, 3);
    let b = spawn(&mut w, BBB, 4);
    spawn(&mut w, CCC, 2); // 中立 CCC のユニットが AAA 領 P2 にいる
    mv(&mut w, a, 5).unwrap();
    let mut ev = Vec::new();
    for _ in 0..10 {
        ev.extend(w.step());
    }
    assert!(ev.iter().any(|e| matches!(e, WorldEvent::BattleStarted { province, .. } if *province == p(4))));
    assert!(!ev.iter().any(|e| matches!(e, WorldEvent::UnitMoveBlocked { .. })));
    assert_eq!(loc(&w, a), p(3));
    assert!(moving(&w, a), "攻撃側は移動を保持したまま留まる");
    // B が去れば (戦闘は攻撃側の勝ちで終わり) 入れる。中立・同陣営のユニットは妨げない。
    apply(&mut w, SimCommand::DisbandUnit { unit: b });
    assert!(w.battles().is_empty());
    apply(&mut w, SimCommand::StopUnit { unit: a });
    let d = spawn(&mut w, AAA, 3);
    mv(&mut w, d, 1).unwrap();
    mv(&mut w, a, 4).unwrap();
    step_until_idle(&mut w, 20);
    assert_eq!(loc(&w, a), p(4));
    assert_eq!(loc(&w, d), p(1), "中立 CCC のユニットがいる P2 を通過できる");
}

#[test]
fn entry_is_rechecked_when_reaching_the_edge() {
    let mut w = strip();
    war(&mut w, AAA, BBB);
    let a = spawn(&mut w, AAA, 3);
    mv(&mut w, a, 5).unwrap();
    w.step();
    // 移動途中で講和 → P4 は中立国の領土になる。ユニットは自国領なので取り消されない。
    apply(&mut w, SimCommand::MakePeace { a: AAA, b: BBB, terms: Default::default() });
    assert!(moving(&w, a));
    let ev = step_until_idle(&mut w, 10);
    assert!(ev.contains(&WorldEvent::UnitMoveBlocked {
        unit: a,
        at: p(3),
        next: p(4),
        reason: MoveBlockReason::CannotEnter,
    }));
}

#[test]
fn occupation_and_liberation() {
    let mut w = strip();
    war(&mut w, AAA, BBB);
    let a = spawn(&mut w, AAA, 3);
    mv(&mut w, a, 5).unwrap();
    w.lookup_dirty = false;
    let ev = step_until_idle(&mut w, 20);
    assert_eq!(loc(&w, a), p(5));
    assert_eq!((controller(&w, 4), controller(&w, 5)), (AAA, AAA));
    let occupied5 = WorldEvent::ProvinceControllerChanged {
        province: p(5),
        old_controller: BBB,
        new_controller: AAA,
    };
    assert!(ev.contains(&WorldEvent::ProvinceControllerChanged {
        province: p(4),
        old_controller: BBB,
        new_controller: AAA,
    }));
    assert!(w.lookup_dirty);
    assert_eq!(hatched(&w), vec![4, 5]);
    // UnitMoved → 占領 → UnitArrived の順。
    let i = |e: &WorldEvent| ev.iter().position(|x| x == e).unwrap();
    assert!(i(&WorldEvent::UnitMoved { unit: a, from: p(4), to: p(5) }) < i(&occupied5));
    assert!(i(&occupied5) < i(&WorldEvent::UnitArrived { unit: a, at: p(5) }));

    // BBB の傀儡 CCC が取り返す: 陣営 (BBB) の領土なので controller は所有国 BBB へ (解放)。
    set_parent(&mut w, CCC, Some(BBB));
    let c = spawn(&mut w, CCC, 6);
    apply(&mut w, SimCommand::DisbandUnit { unit: a });
    mv(&mut w, c, 4).unwrap();
    step_until_idle(&mut w, 20);
    assert_eq!((controller(&w, 4), controller(&w, 5)), (BBB, BBB));
    assert!(hatched(&w).is_empty());

    // 同じ陣営の領土に入っても controller は変わらない。
    let b = spawn(&mut w, BBB, 6);
    mv(&mut w, b, 7).unwrap(); // 傀儡 CCC の領土
    let ev = step_until_idle(&mut w, 20);
    assert_eq!(loc(&w, b), p(7));
    assert_eq!(controller(&w, 7), CCC);
    assert!(!ev
        .iter()
        .any(|e| matches!(e, WorldEvent::ProvinceControllerChanged { .. })));
}

#[test]
fn peace_restores_occupation_between_the_two_camps_only() {
    let mut w = strip();
    set_parent(&mut w, DDD, Some(AAA));
    war(&mut w, AAA, BBB);
    war(&mut w, AAA, CCC);
    // AAA 陣営 (傀儡 DDD) が BBB 領 P4 を、BBB が AAA 領 P3 を、CCC が DDD 領 P8 を占領中。
    w.provinces[4].controller = Some(DDD);
    w.provinces[3].controller = Some(BBB);
    w.provinces[8].controller = Some(CCC);
    w.lookup_dirty = false;
    let r = w
        .apply_command(SimCommand::MakePeace { a: BBB, b: DDD, terms: Default::default() })
        .unwrap();
    assert_eq!(r.events[0], WorldEvent::WarEnded { a: AAA, b: BBB });
    assert_eq!((controller(&w, 4), controller(&w, 3)), (BBB, AAA));
    assert_eq!(controller(&w, 8), CCC, "別の戦争 (AAA-CCC) の占領は残る");
    assert!(w.lookup_dirty);
    assert_eq!(hatched(&w), vec![8]);
    let wars: Vec<_> = w.wars().iter().copied().collect();
    assert_eq!(wars, vec![(AAA, CCC)]);
}

#[test]
fn war_end_cancels_moves_in_enemy_territory_and_unit_can_go_home() {
    let mut w = strip();
    war(&mut w, AAA, BBB);
    let a = spawn(&mut w, AAA, 4); // 敵領 P4 から更に奥へ
    let home = spawn(&mut w, AAA, 2); // 自国領内を移動中
    mv(&mut w, a, 6).unwrap();
    mv(&mut w, home, 1).unwrap();
    w.step();
    let ev = apply(&mut w, SimCommand::MakePeace { a: AAA, b: BBB, terms: Default::default() });
    assert!(ev.contains(&cancelled(a, MoveCancelReason::WarEnded)));
    assert!(!ev
        .iter()
        .any(|e| matches!(e, WorldEvent::UnitMoveCancelled { unit, .. } if *unit == home)));
    assert!(!moving(&w, a));
    assert!(moving(&w, home));
    // 取り残されたユニットは現在地を始点に自国領へは戻れる。中立になった BBB 領の奥へは行けない。
    assert!(matches!(mv(&mut w, a, 5), Err(CommandError::NoPath { .. })));
    mv(&mut w, a, 3).unwrap();
    step_until_idle(&mut w, 20);
    assert_eq!(loc(&w, a), p(3));
    assert_eq!(controller(&w, 4), BBB, "講和で占領は戻り、通過しても占領し直さない");
    assert!(hatched(&w).is_empty());
}

#[test]
fn set_parent_ends_wars_of_the_new_puppet_and_restores_occupation() {
    let mut w = strip();
    war(&mut w, AAA, BBB);
    let a = spawn(&mut w, AAA, 3);
    mv(&mut w, a, 6).unwrap();
    for _ in 0..4 {
        w.step();
    }
    assert_eq!((loc(&w, a), controller(&w, 4)), (p(4), AAA));
    assert_eq!(hatched(&w), vec![4]);

    // BBB が CCC の傀儡になる → BBB は最上位でなくなり AAA-BBB 戦争が自動終了。
    let r = w
        .apply_command(SimCommand::SetParent { realm: BBB, parent: Some(CCC) })
        .unwrap();
    assert_eq!(
        &r.events[..2],
        &[
            WorldEvent::WarEnded { a: AAA, b: BBB },
            WorldEvent::ProvinceControllerChanged {
                province: p(4),
                old_controller: AAA,
                new_controller: BBB,
            },
        ]
    );
    assert!(r.events.contains(&cancelled(a, MoveCancelReason::WarEnded)));
    assert!(r.events.iter().any(|e| matches!(e, WorldEvent::RealmParentChanged { .. })));
    // BBB 領 P4 に取り残された AAA のユニットは、最寄りの AAA 領 P3 へ追放される。
    assert_eq!(
        r.events.last(),
        Some(&WorldEvent::UnitExpelled { unit: a, from: p(4), to: p(3) })
    );
    assert_eq!(loc(&w, a), p(3));
    assert!(r.message.contains("自動終了"), "{}", r.message);
    assert!(w.wars().is_empty());
    assert!(hatched(&w).is_empty(), "占領斜線が残らない");
    // 自国領内は引き続き移動できる。
    mv(&mut w, a, 1).unwrap();
    step_until_idle(&mut w, 30);
    assert_eq!(loc(&w, a), p(1));

    // 独立化 (None) では戦争は終わらない。既に傀儡の Realm の付け替えも戦争に影響しない。
    set_parent(&mut w, BBB, None);
    war(&mut w, AAA, BBB);
    set_parent(&mut w, DDD, Some(CCC));
    assert_eq!(w.wars().len(), 1);
    // 同じ宗主の再指定 (変更なし) も戦争を終わらせない。
    set_parent(&mut w, DDD, Some(CCC));
    assert_eq!(w.wars().len(), 1);
}

#[test]
fn annex_ends_wars_of_the_target_before_transferring_territory() {
    let mut w = strip();
    war(&mut w, AAA, BBB);
    // AAA が BBB 領 P4 を、BBB が AAA 領 P3 を占領中。BBB のユニットが AAA 領内を移動中。
    w.provinces[4].controller = Some(AAA);
    w.provinces[3].controller = Some(BBB);
    let b = spawn(&mut w, BBB, 2);
    mv(&mut w, b, 3).unwrap();
    // CCC が BBB を併合: 戦争終了で占領を戻してから領土移譲。
    let r = w
        .apply_command(SimCommand::Annex { target: BBB, by: CCC })
        .unwrap();
    assert_eq!(r.events[0], WorldEvent::WarEnded { a: AAA, b: BBB });
    let pos = |f: fn(&WorldEvent) -> bool| r.events.iter().position(f).unwrap();
    assert!(
        pos(|e| matches!(e, WorldEvent::WarEnded { .. }))
            < pos(|e| matches!(e, WorldEvent::RealmAnnexed { .. }))
    );
    assert!(r.events.contains(&cancelled(b, MoveCancelReason::WarEnded)));
    assert_eq!(controller(&w, 3), AAA, "BBB の占領は AAA へ戻り、CCC には移らない");
    assert_eq!(controller(&w, 4), CCC, "BBB 領は占領解除後に CCC へ移譲");
    assert_eq!(w.province_owner(p(4)), CCC);
    assert!(w.wars().is_empty());
    assert!(hatched(&w).is_empty(), "占領斜線が残らない");
    assert!(w.unit(b).is_none(), "被併合国のユニットは解散される");
    assert!(r.events.contains(&WorldEvent::UnitDisbanded { unit: b }));
    assert!(
        pos(|e| matches!(e, WorldEvent::RealmAnnexed { .. }))
            < pos(|e| matches!(e, WorldEvent::UnitDisbanded { .. }))
    );

    // 交戦相手そのものを併合する場合も、占領を戻してから全土を引き継ぐ。
    let mut w = strip();
    war(&mut w, AAA, BBB);
    w.provinces[3].controller = Some(BBB);
    w.provinces[5].controller = Some(AAA);
    w.apply_command(SimCommand::Annex { target: BBB, by: AAA })
        .unwrap();
    assert_eq!((controller(&w, 3), controller(&w, 5)), (AAA, AAA));
    assert!(w.wars().is_empty() && hatched(&w).is_empty());
}

#[test]
fn step_n_matches_repeated_step_with_units() {
    let build = || {
        let mut w = strip();
        war(&mut w, AAA, BBB);
        let a = spawn(&mut w, AAA, 1);
        let b = spawn(&mut w, BBB, 6);
        mv(&mut w, a, 5).unwrap();
        mv(&mut w, b, 2).unwrap();
        w
    };
    let not_tick = |e: &WorldEvent| !matches!(e, WorldEvent::TickAdvanced { .. });
    let mut one = build();
    let mut ev1 = Vec::new();
    for _ in 0..40 {
        ev1.extend(one.step().into_iter().filter(not_tick));
    }
    let mut bulk = build();
    let ev2: Vec<_> = bulk.step_n(40).unwrap().into_iter().filter(not_tick).collect();
    assert_eq!(ev1, ev2);
    assert_eq!(one.state_hash(), bulk.state_hash());
    assert!(ev1
        .iter()
        .any(|e| matches!(e, WorldEvent::BattleStarted { .. })));
}

#[test]
fn same_tick_moves_are_resolved_in_unit_id_order() {
    // 敵どうしが同じ tick に同じ空きプロヴィンス P4 へ入ろうとする: ID の小さい方が入り、
    // 大きい方はそこへ攻撃をかける (M3c: 戦闘になる)。
    let mut w = strip();
    war(&mut w, AAA, BBB);
    let a = spawn(&mut w, AAA, 3);
    let b = spawn(&mut w, BBB, 5);
    mv(&mut w, a, 4).unwrap();
    mv(&mut w, b, 4).unwrap();
    let mut ev = Vec::new();
    for _ in 0..3 {
        ev.extend(w.step());
    }
    assert_eq!(loc(&w, a), p(4));
    assert_eq!(loc(&w, b), p(5));
    let battle = w.battle_at(p(4)).expect("b が a に攻撃をかける");
    assert_eq!((battle.attackers.clone(), battle.defenders.clone()), (vec![b], vec![a]));
    assert!(ev.contains(&WorldEvent::UnitJoinedBattle {
        battle: battle.id,
        unit: b,
        side: crate::types::BattleSide::Attacker,
    }));
}

fn scenario_run(w: &mut World) -> (Vec<u64>, ReplayLog) {
    let mut rec = ReplayRecorder::start(w, 7);
    let mut hashes = Vec::new();
    let cmds: Vec<(u64, SimCommand)> = vec![
        (0, SimCommand::DeclareWar { a: AAA, b: BBB }),
        (0, SimCommand::SpawnUnit { owner: AAA, province: p(1), unit_type: None }),
        (0, SimCommand::SpawnUnit { owner: AAA, province: p(2), unit_type: None }),
        (0, SimCommand::SpawnUnit { owner: BBB, province: p(6), unit_type: None }),
        (0, SimCommand::MoveUnit { unit: UnitId(1), to: p(5) }),
        (0, SimCommand::MoveUnit { unit: UnitId(2), to: p(4) }),
        (0, SimCommand::MoveUnit { unit: UnitId(3), to: p(3) }),
        (5, SimCommand::StopUnit { unit: UnitId(2) }),
        (6, SimCommand::MoveUnit { unit: UnitId(2), to: p(5) }),
        (20, SimCommand::MakePeace { a: AAA, b: BBB, terms: Default::default() }),
        (21, SimCommand::DisbandUnit { unit: UnitId(3) }),
    ];
    let mut i = 0;
    for tick in 0..30u64 {
        while i < cmds.len() && cmds[i].0 == tick {
            rec.apply(w, cmds[i].1.clone()).unwrap();
            i += 1;
        }
        w.step();
        hashes.push(w.state_hash());
    }
    let log = rec.finish(w);
    (hashes, log)
}

#[test]
fn deterministic_state_hash_sequence_and_replay() {
    let dir = write_strip(None, None);
    let mut w1 = World::load_from_dir(&dir).unwrap();
    let mut w2 = World::load_from_dir(&dir).unwrap();
    let (h1, log1) = scenario_run(&mut w1);
    let (h2, log2) = scenario_run(&mut w2);
    assert_eq!(h1, h2);
    assert_eq!(log1.to_json_pretty(), log2.to_json_pretty());
    // 毎 tick 何かが動くので hash 列は変化している。
    assert!(h1.windows(2).filter(|p| p[0] != p[1]).count() > 10);

    let json = log1.to_json_pretty();
    assert!(json.contains("\"kind\": \"move_unit\""), "{json}");
    assert!(json.contains("\"kind\": \"declare_war\""), "{json}");
    let parsed = ReplayLog::from_json(&json).unwrap();
    let mut fresh = World::load_from_dir(&dir).unwrap();
    let outcome = ReplayLog::run(&mut fresh, &parsed).unwrap();
    assert_eq!(outcome.end_state_hash, log1.end_state_hash);
    assert_eq!(fresh.state_hash(), w1.state_hash());
    assert_eq!(fresh.units(), w1.units());
}

#[test]
fn state_hash_covers_units_movement_and_wars() {
    let mut w = strip();
    let h0 = w.state_hash();
    let u = spawn(&mut w, AAA, 1);
    let h1 = w.state_hash();
    assert_ne!(h0, h1);
    mv(&mut w, u, 3).unwrap();
    let h2 = w.state_hash();
    assert_ne!(h1, h2, "movement の有無・path");
    // progress だけが変わっても hash は変わる。
    let mut other = w.clone();
    other.units[0].movement.as_mut().unwrap().progress = Fixed::from_milli(1);
    assert_ne!(other.state_hash(), w.state_hash());
    war(&mut w, AAA, BBB);
    let h3 = w.state_hash();
    assert_ne!(h2, h3, "wars");
    // 解散しても next_unit_id が残るので、配置前とは一致しない。
    apply(&mut w, SimCommand::MakePeace { a: AAA, b: BBB, terms: Default::default() });
    apply(&mut w, SimCommand::DisbandUnit { unit: u });
    assert_ne!(w.state_hash(), h0);
    // 版の値そのものはリテラルで書かない (版を上げるたびに直さずに済むように)。
    const _: () = assert!(crate::STATE_HASH_VERSION >= 3);
}

#[test]
fn units_json_loads_in_order_and_is_part_of_data_hash() {
    let units = r#"[{"owner":"aaa","province":1},{"owner":"BBB","province":4},{"owner":"AAA","province":2}]"#;
    let w = load(None, Some(units));
    let got: Vec<_> = w
        .units()
        .iter()
        .map(|u| (u.id.0, u.owner, u.location.0))
        .collect();
    assert_eq!(got, vec![(1, AAA, 1), (2, BBB, 4), (3, AAA, 2)]);
    assert_eq!(w.next_unit_id(), 4);
    let plain = strip();
    assert_ne!(w.data_hash(), plain.data_hash());
    // JSON の書式では変わらず、値が変われば変わる。
    let pretty = units.replace(',', ",\n  ");
    assert_eq!(w.data_hash(), load(None, Some(&pretty)).data_hash());
    let moved = units.replace("\"province\":2", "\"province\":3");
    assert_ne!(w.data_hash(), load(None, Some(&moved)).data_hash());
    // 空配列はファイル無しと区別する。
    let empty = load(None, Some("[]"));
    assert!(empty.units().is_empty());
    assert_ne!(empty.data_hash(), plain.data_hash());
}

#[test]
fn rules_are_hashed_only_when_present() {
    let none = load(Some("{}"), None);
    let empty_rules = load(Some(r#"{ "rules": {} }"#), None);
    let fast = load(Some(r#"{ "rules": { "unit_speed": 20 } }"#), None);
    assert_eq!(none.data_hash(), empty_rules.data_hash());
    assert_ne!(none.data_hash(), fast.data_hash());
    assert_eq!(none.scenario().rules.unit_speed(), crate::DEFAULT_UNIT_SPEED);
    let bad = World::load_from_dir(write_strip(Some(r#"{ "rules": { "unit_speed": 0 } }"#), None));
    assert!(matches!(bad, Err(LoadError::InvalidUnitSpeed { .. })));
}

#[test]
fn units_json_rejects_bad_entries_and_reload_rolls_back() {
    let bad = |units: &str| World::load_from_dir(write_strip(None, Some(units))).unwrap_err();
    let e = bad(r#"[{"owner":"ZZZ","province":1}]"#);
    assert!(matches!(e, LoadError::UnknownUnitOwner { index: 0, .. }), "{e}");
    let e = bad(r#"[{"owner":"AAA","province":1},{"owner":"NONE","province":1}]"#);
    assert!(matches!(e, LoadError::UnknownUnitOwner { index: 1, .. }), "{e}");
    let e = bad(r#"[{"owner":"AAA","province":99}]"#);
    assert!(matches!(e, LoadError::UnknownUnitProvince { province: 99, .. }), "{e}");
    let e = bad(r#"[{"owner":"AAA","province":0}]"#);
    assert!(matches!(e, LoadError::UnknownUnitProvince { province: 0, .. }), "{e}");
    let e = bad(r#"[{"owner":"AAA","province":9}]"#);
    assert!(matches!(e, LoadError::NonLandUnitProvince { province: 9, .. }), "{e}");
    let e = bad(r#"[{"owner":"AAA","province":10}]"#);
    assert!(matches!(e, LoadError::NonLandUnitProvince { province: 10, .. }), "{e}");
    let e = bad(r#"[{"owner":"AAA","province":1,"x":1}]"#);
    assert!(matches!(e, LoadError::Json { .. }), "{e}");

    let dir = write_strip(None, Some(r#"[{"owner":"AAA","province":1}]"#));
    let mut w = World::load_from_dir(&dir).unwrap();
    let before = format!("{w:?}");
    std::fs::write(
        dir.join("data/units.json"),
        r#"[{"owner":"AAA","province":9}]"#,
    )
    .unwrap();
    assert!(w.reload_from_dir(&dir).is_err());
    assert_eq!(format!("{w:?}"), before);
}

#[test]
fn eta_matches_actual_arrival_and_does_not_change_state() {
    // 速度 500・辺コスト 1250: 1 辺目 3 tick (余り 250) + 2 辺目 2 tick = 5 tick。
    let mut w = strip();
    let u = spawn(&mut w, AAA, 1);
    assert_eq!(w.unit_eta_ticks(u), None, "移動していなければ None");
    assert_eq!(w.unit_eta_ticks(UnitId(999)), None);
    mv(&mut w, u, 3).unwrap();
    let hash = w.state_hash();
    assert_eq!(w.unit_eta_ticks(u), Some(5));
    assert_eq!(w.state_hash(), hash, "見込み計算は状態を変えない");
    for expected in [4, 3, 2, 1] {
        w.step();
        assert_eq!(w.unit_eta_ticks(u), Some(expected));
    }
    w.step();
    assert!(!moving(&w, u));
    assert_eq!(w.unit_eta_ticks(u), None);

    // 速度が辺コストより大きくても 1 tick 1 プロヴィンス。
    let mut fast = load(Some(r#"{ "rules": { "unit_speed": 5000 } }"#), None);
    let u = spawn(&mut fast, AAA, 1);
    mv(&mut fast, u, 3).unwrap();
    assert_eq!(fast.unit_eta_ticks(u), Some(2));
}

#[test]
fn annex_disbands_only_the_target_units() {
    let mut w = strip();
    let a = spawn(&mut w, AAA, 1);
    let b1 = spawn(&mut w, BBB, 6);
    let b2 = spawn(&mut w, BBB, 5);
    let r = w
        .apply_command(SimCommand::Annex { target: BBB, by: CCC })
        .unwrap();
    assert!(w.unit(a).is_some());
    assert!(w.unit(b1).is_none() && w.unit(b2).is_none());
    let disbanded: Vec<_> = r
        .events
        .iter()
        .filter(|e| matches!(e, WorldEvent::UnitDisbanded { .. }))
        .cloned()
        .collect();
    assert_eq!(
        disbanded,
        vec![
            WorldEvent::UnitDisbanded { unit: b1 },
            WorldEvent::UnitDisbanded { unit: b2 }
        ]
    );
}

// ---- 占領の正規化 (M3c Step 1) ----

fn changed(province: u16, old: RealmId, new: RealmId) -> WorldEvent {
    WorldEvent::ProvinceControllerChanged {
        province: p(province),
        old_controller: old,
        new_controller: new,
    }
}

#[test]
fn independence_of_a_puppet_restores_occupation_it_held_for_its_old_camp() {
    let mut w = strip();
    set_parent(&mut w, CCC, Some(AAA)); // CCC は AAA の傀儡
    war(&mut w, AAA, BBB);
    // 傀儡 CCC のユニットが BBB 領 P6 を占領し、更に P4 へ向かって移動中。
    let c = spawn(&mut w, CCC, 7);
    mv(&mut w, c, 4).unwrap();
    for _ in 0..3 {
        w.step();
    }
    assert_eq!((loc(&w, c), controller(&w, 6)), (p(6), CCC));
    assert!(moving(&w, c));
    // AAA 自身の占領 (P4) は、独立後も AAA-BBB 戦争が続くので残る。
    w.provinces[4].controller = Some(AAA);
    assert_eq!(hatched(&w), vec![4, 6]);

    w.lookup_dirty = false;
    let r = w
        .apply_command(SimCommand::SetParent { realm: CCC, parent: None })
        .unwrap();
    assert_eq!(controller(&w, 6), BBB, "戦争中でなくなった占領は所有国へ戻る");
    assert_eq!(controller(&w, 4), AAA, "戦争中の陣営の占領は残る");
    assert!(w.lookup_dirty);
    assert_eq!(hatched(&w), vec![4]);
    assert_eq!(
        &r.events[r.events.len() - 3..],
        &[
            changed(6, CCC, BBB),
            cancelled(c, MoveCancelReason::SideChanged),
            WorldEvent::UnitExpelled { unit: c, from: p(6), to: p(7) },
        ]
    );
    assert!(r.message.contains("中立化"), "{}", r.message);
    assert!(!moving(&w, c));
    // 中立になった BBB 領に取り残されたユニットは、最寄りの CCC 領 P7 へ追放される。
    assert_eq!(w.top_realm(CCC), CCC);
    assert_eq!(loc(&w, c), p(7));
    assert_eq!(controller(&w, 6), BBB, "追放で占領し直さない");
}

#[test]
fn annex_that_detaches_a_puppet_restores_its_occupation() {
    // AAA <- BBB <- DDD、AAA は CCC と戦争中。DDD が CCC 領 P7 を占領している。
    let mut w = strip();
    set_parent(&mut w, BBB, Some(AAA));
    set_parent(&mut w, DDD, Some(BBB));
    war(&mut w, AAA, CCC);
    let d = spawn(&mut w, DDD, 8);
    mv(&mut w, d, 6).unwrap(); // P7 (CCC 領) を経て P6 (BBB 領) へ
    for _ in 0..3 {
        w.step();
    }
    assert_eq!((loc(&w, d), controller(&w, 7)), (p(7), DDD));
    assert!(moving(&w, d));

    // AAA が中間の BBB を併合: DDD と BBB は独立し、DDD と CCC の間に戦争は無い。
    let r = w
        .apply_command(SimCommand::Annex { target: BBB, by: AAA })
        .unwrap();
    assert_eq!(w.top_realm(DDD), DDD);
    assert_eq!(controller(&w, 7), CCC, "切り離された傀儡の占領は所有国へ戻る");
    assert!(hatched(&w).is_empty());
    assert_eq!(
        &r.events[r.events.len() - 3..],
        &[
            changed(7, DDD, CCC),
            cancelled(d, MoveCancelReason::SideChanged),
            WorldEvent::UnitExpelled { unit: d, from: p(7), to: p(8) },
        ]
    );
    assert_eq!(loc(&w, d), p(8), "最寄りの DDD 領へ追放");
    assert!(r.message.contains("中立化"), "{}", r.message);
    assert!(!moving(&w, d));
    assert_eq!(w.wars().len(), 1, "AAA-CCC 戦争は続く");
}

#[test]
fn manual_occupation_survives_everything_except_set_parent_annex_and_peace() {
    let mut w = strip();
    // 戦争なしで BBB が AAA 領 P3 を占領 (SetController はデバッグ用なので許される)。
    apply(&mut w, SimCommand::SetController { province: p(3), realm: BBB });
    assert_eq!(controller(&w, 3), BBB);
    // SetOwner・ユニット操作・宣戦は正規化しない。
    apply(&mut w, SimCommand::SetOwner { state: crate::types::StateId(3), realm: DDD });
    spawn(&mut w, AAA, 1);
    war(&mut w, CCC, DDD);
    apply(&mut w, SimCommand::SetController { province: p(2), realm: CCC });
    assert_eq!((controller(&w, 3), controller(&w, 2)), (BBB, CCC));
    assert_eq!(hatched(&w), vec![2, 3]);

    // 無関係な陣営の SetParent でも、全体の正規化が走って戦争中でない占領は戻る (CCC-DDD は戦争中)。
    let ev = set_parent(&mut w, BBB, Some(AAA));
    assert_eq!(controller(&w, 3), AAA, "同じ陣営になった占領も戻る");
    assert_eq!(controller(&w, 2), AAA, "戦争相手でない CCC の占領も戻る");
    assert!(ev.contains(&changed(3, BBB, AAA)) && ev.contains(&changed(2, CCC, AAA)));
    assert!(hatched(&w).is_empty());

    // MakePeace でも、その戦争と無関係な (戦争中でない) 占領が戻る。
    apply(&mut w, SimCommand::SetController { province: p(1), realm: DDD });
    let ev = apply(&mut w, SimCommand::MakePeace { a: CCC, b: DDD, terms: Default::default() });
    assert_eq!(controller(&w, 1), AAA);
    assert!(ev.contains(&changed(1, DDD, AAA)));
    assert!(hatched(&w).is_empty());
}

#[test]
fn normalization_leaves_units_of_the_owning_camp_and_valid_wartime_occupation_alone() {
    let mut w = strip();
    war(&mut w, AAA, BBB);
    // 戦争中の占領 (AAA が P4 を、BBB が P3 を占領) は SetParent でも残る。
    w.provinces[4].controller = Some(AAA);
    w.provinces[3].controller = Some(BBB);
    let a = spawn(&mut w, AAA, 1);
    mv(&mut w, a, 2).unwrap();
    let r = w
        .apply_command(SimCommand::SetParent { realm: DDD, parent: Some(CCC) })
        .unwrap();
    assert_eq!((controller(&w, 4), controller(&w, 3)), (AAA, BBB));
    assert_eq!(hatched(&w), vec![3, 4]);
    assert!(moving(&w, a));
    assert_eq!(r.events.len(), 1, "{:?}", r.events);
    assert!(!r.message.contains("中立化"));
}

#[test]
fn peace_expels_units_stranded_deep_in_former_enemy_land() {
    // AAA のユニットが BBB 領の奥 P6 にいる状態で講和 → P6 から最寄りの AAA 領 P3 へ追放される。
    let mut w = strip();
    war(&mut w, AAA, BBB);
    let a = spawn(&mut w, AAA, 3);
    mv(&mut w, a, 6).unwrap();
    step_until_idle(&mut w, 40);
    assert_eq!(loc(&w, a), p(6));
    let r = w
        .apply_command(SimCommand::MakePeace { a: AAA, b: BBB, terms: Default::default() })
        .unwrap();
    assert!(r.events.contains(&WorldEvent::UnitExpelled { unit: a, from: p(6), to: p(3) }));
    assert_eq!(loc(&w, a), p(3));
    assert!(!moving(&w, a));
    assert!(r.message.contains("追放 1"), "{}", r.message);
    // 追放後は自国領内を普通に動ける。
    mv(&mut w, a, 1).unwrap();
    step_until_idle(&mut w, 30);
    assert_eq!(loc(&w, a), p(1));
}

#[test]
fn stranded_unit_without_reachable_own_land_is_disbanded() {
    // DDD の唯一の領土 P8 を BBB に渡してから講和すると、DDD のユニットは行き場がなく解散する。
    let mut w = strip();
    war(&mut w, DDD, CCC);
    let d = spawn(&mut w, DDD, 8);
    mv(&mut w, d, 7).unwrap();
    step_until_idle(&mut w, 20);
    assert_eq!(loc(&w, d), p(7));
    apply(&mut w, SimCommand::SetOwner { state: crate::types::StateId(4), realm: BBB });
    let r = w
        .apply_command(SimCommand::MakePeace { a: DDD, b: CCC, terms: Default::default() })
        .unwrap();
    assert!(r.events.contains(&WorldEvent::UnitDisbanded { unit: d }));
    assert!(w.unit(d).is_none());
    assert!(r.message.contains("行き場なく解散 1"), "{}", r.message);
}

#[test]
fn units_in_enterable_land_are_not_expelled() {
    // 自国領・戦争継続中の敵領にいるユニットは動かされない。
    let mut w = strip();
    war(&mut w, AAA, BBB);
    war(&mut w, AAA, CCC);
    let a1 = spawn(&mut w, AAA, 1);
    let a2 = spawn(&mut w, AAA, 3);
    mv(&mut w, a2, 4).unwrap();
    step_until_idle(&mut w, 20);
    assert_eq!(loc(&w, a2), p(4));
    // AAA-CCC だけ講和。a2 は戦争中の BBB 領にいるので残る。
    let r = w
        .apply_command(SimCommand::MakePeace { a: AAA, b: CCC, terms: Default::default() })
        .unwrap();
    assert!(!r.events.iter().any(|e| matches!(e, WorldEvent::UnitExpelled { .. })));
    assert_eq!((loc(&w, a1), loc(&w, a2)), (p(1), p(4)));
}
