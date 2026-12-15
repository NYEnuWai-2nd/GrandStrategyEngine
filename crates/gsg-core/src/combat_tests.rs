//! `combat.rs` の単体テスト (`units_tests.rs` の帯状マップを使う)。
//!
//! ```text
//! P1 P2 P3 | P4 P5 P6 | P7 | P8   (AAA | BBB | CCC | DDD、横の辺コスト 1250)
//! ```

use crate::command::SimCommand;
use crate::fixed::Fixed;
use crate::replay::{ReplayLog, ReplayRecorder};
use crate::types::{
    BattleId, BattleSide, MoveBlockReason, UnitId, WorldEvent,
};
use crate::units::tests::{
    apply, controller, load, loc, moving, mv, p, progress, spawn, war, write_strip, AAA, BBB,
    CCC, DDD,
};
use crate::world::World;

/// 損害 0 (戦闘の構造だけを見る)。
const NO_DAMAGE: &str = r#"{ "rules": { "unit_speed": 500, "combat_damage_rate": 0 } }"#;
/// ばらつき 0 (損害が決定的)。
const NO_SPREAD: &str = r#"{ "rules": { "unit_speed": 500, "combat_spread_permille": 0 } }"#;

fn no_damage() -> World {
    load(Some(NO_DAMAGE), None)
}

fn steps(w: &mut World, n: u32) -> Vec<WorldEvent> {
    let mut ev = Vec::new();
    for _ in 0..n {
        ev.extend(w.step());
    }
    ev
}

fn strength(w: &World, u: UnitId) -> Fixed {
    w.unit(u).unwrap().strength
}

fn set_strength(w: &mut World, unit: UnitId, value: i64) {
    apply(w, SimCommand::SetStrength { unit, strength: Fixed::from_int(value) });
}

fn ended(ev: &[WorldEvent]) -> Vec<(BattleId, Option<BattleSide>)> {
    ev.iter()
        .filter_map(|e| match e {
            WorldEvent::BattleEnded { battle, winner, .. } => Some((*battle, *winner)),
            _ => None,
        })
        .collect()
}

/// AAA のユニット `a` (P3) を P4 の BBB ユニット `b` へ向かわせ、戦闘が始まるまで進める。
fn start_battle(w: &mut World) -> (UnitId, UnitId) {
    war(w, AAA, BBB);
    let a = spawn(w, AAA, 3);
    let b = spawn(w, BBB, 4);
    mv(w, a, 5).unwrap();
    let ev = steps(w, 3); // 1250 / 500 → 3 tick 目に辺コストへ達する
    assert!(ev.contains(&WorldEvent::BattleStarted { battle: BattleId(1), province: p(4) }), "{ev:?}");
    (a, b)
}

#[test]
fn battle_starts_with_attacker_holding_position_and_truncated_progress() {
    let mut w = no_damage();
    let (a, b) = start_battle(&mut w);
    let battle = w.battle_at(p(4)).unwrap();
    assert_eq!(battle.id, BattleId(1));
    assert_eq!((battle.attackers.clone(), battle.defenders.clone()), (vec![a], vec![b]));
    assert_eq!(battle.start_tick, 3);
    assert_eq!(w.next_battle_id(), 2);
    assert_eq!(loc(&w, a), p(3));
    assert!(moving(&w, a));
    // 1500 だった進捗を辺コスト 1250 に切り詰め、参加中は加算しない (凍結)。
    assert_eq!(progress(&w, a), Fixed::from_int(1250));
    steps(&mut w, 10);
    assert_eq!(progress(&w, a), Fixed::from_int(1250));
    assert_eq!(loc(&w, a), p(3));
    assert_eq!(w.attacking_battle(a).unwrap().id, BattleId(1));
    assert_eq!(w.defending_battle(b).unwrap().id, BattleId(1));
}

#[test]
fn attackers_join_leave_and_defenders_join_on_arrival_and_leave_by_moving() {
    let mut w = no_damage();
    let (a, b) = start_battle(&mut w);
    // 2 体目の攻撃側: 同じく P4 へ向かう AAA ユニットが合流する。
    let a2 = spawn(&mut w, AAA, 3);
    mv(&mut w, a2, 4).unwrap();
    let ev = steps(&mut w, 3);
    assert!(ev.contains(&WorldEvent::UnitJoinedBattle { battle: BattleId(1), unit: a2, side: BattleSide::Attacker }));
    // 戦場に配置された BBB ユニットは防御側に加わる。
    let b2 = spawn(&mut w, BBB, 4);
    // 戦場へ入ってきた BBB ユニットも防御側に加わる。
    let b3 = spawn(&mut w, BBB, 5);
    mv(&mut w, b3, 4).unwrap();
    let ev = steps(&mut w, 3);
    assert!(ev.contains(&WorldEvent::UnitJoinedBattle { battle: BattleId(1), unit: b3, side: BattleSide::Defender }));
    let battle = w.battle_at(p(4)).unwrap();
    assert_eq!(battle.attackers, vec![a, a2]);
    assert_eq!(battle.defenders, vec![b, b2, b3]);

    // 攻撃側: StopUnit で抜ける。同じ行き先 (次が P4) の再命令では抜けない。
    let ev = apply(&mut w, SimCommand::StopUnit { unit: a2 });
    assert!(ev.contains(&WorldEvent::UnitLeftBattle { battle: BattleId(1), unit: a2 }));
    let ev = mv(&mut w, a, 4).unwrap();
    assert!(!ev.iter().any(|e| matches!(e, WorldEvent::UnitLeftBattle { .. })));
    assert_eq!(progress(&w, a), Fixed::from_int(1250), "次の行き先が同じなら進捗を引き継ぐ");
    // 別の行き先への MoveUnit でも抜ける。
    mv(&mut w, a2, 4).unwrap();
    steps(&mut w, 3);
    assert!(w.battle_at(p(4)).unwrap().attackers.contains(&a2));
    let ev = mv(&mut w, a2, 1).unwrap();
    assert!(ev.contains(&WorldEvent::UnitLeftBattle { battle: BattleId(1), unit: a2 }));

    // 防御側: 命令を受けても戦場にいる間は抜けず、離れたら抜ける。
    mv(&mut w, b2, 6).unwrap();
    assert!(w.battle_at(p(4)).unwrap().defenders.contains(&b2));
    let ev = steps(&mut w, 3);
    assert!(ev.contains(&WorldEvent::UnitLeftBattle { battle: BattleId(1), unit: b2 }));
    assert_eq!(loc(&w, b2), p(5));
    assert_eq!(w.battle_at(p(4)).unwrap().defenders, vec![b, b3]);

    // 最後の攻撃側が抜けたら防御側の勝ち。
    let ev = apply(&mut w, SimCommand::StopUnit { unit: a });
    assert_eq!(ended(&ev), vec![(BattleId(1), Some(BattleSide::Defender))]);
    assert!(w.battles().is_empty());
}

#[test]
fn three_way_join_is_refused_but_non_hostile_third_party_joins() {
    let mut w = no_damage();
    let (a, _b) = start_battle(&mut w);
    // CCC は BBB とも AAA とも戦争中: 攻撃側 (AAA) と戦争中なので合流できず止まる。
    war(&mut w, CCC, BBB);
    war(&mut w, CCC, AAA);
    let c = spawn(&mut w, CCC, 5);
    mv(&mut w, c, 4).unwrap();
    let ev = steps(&mut w, 3);
    assert!(ev.contains(&WorldEvent::UnitMoveBlocked {
        unit: c,
        at: p(5),
        next: p(4),
        reason: MoveBlockReason::HostileUnit,
    }));
    assert!(!moving(&w, c));
    // DDD は BBB とだけ戦争中: 攻撃側として合流できる。
    war(&mut w, DDD, BBB);
    let d = spawn(&mut w, DDD, 5);
    mv(&mut w, d, 4).unwrap();
    steps(&mut w, 3);
    assert_eq!(w.battle_at(p(4)).unwrap().attackers, vec![a, d]);
}

#[test]
fn frozen_attacker_advances_one_province_per_tick_after_a_long_battle() {
    let mut w = no_damage();
    let (a, b) = start_battle(&mut w);
    steps(&mut w, 200); // 長期戦 (損害 0)
    assert_eq!(progress(&w, a), Fixed::from_int(1250));
    let ev = apply(&mut w, SimCommand::DisbandUnit { unit: b });
    assert_eq!(ended(&ev), vec![(BattleId(1), Some(BattleSide::Attacker))]);
    // 次の tick で P4 へ入る (余りは 1 tick 分の 500)。P5 まではさらに 2 tick。
    let mut trail = vec![loc(&w, a)];
    for _ in 0..4 {
        w.step();
        trail.push(loc(&w, a));
    }
    assert_eq!(trail, vec![p(3), p(4), p(4), p(5), p(5)]);
    assert_eq!(controller(&w, 4), AAA, "通常の占領処理が走る");
}

#[test]
fn damage_is_distributed_proportionally_and_remainder_goes_to_lowest_ids() {
    let mut w = no_damage();
    let units: Vec<UnitId> = (0..3).map(|_| spawn(&mut w, AAA, 1)).collect();
    for &u in &units {
        apply(&mut w, SimCommand::SetStrength { unit: u, strength: Fixed::ONE });
    }
    // 1.000 を 3 体 (各 1.000) に: 0.333 ずつ、端数 1 raw は ID 最小へ。
    w.distribute_damage(&units, Fixed::from_int(3), Fixed::ONE);
    let got: Vec<i64> = units.iter().map(|&u| strength(&w, u).raw()).collect();
    assert_eq!(got, vec![666, 667, 667]);
    // 兵力比 2:1 → 損害も 2:1 (0.010 → 0.006 / 0.003、端数 1 raw は ID の小さい方)。
    apply(&mut w, SimCommand::SetStrength { unit: units[0], strength: Fixed::from_int(2) });
    apply(&mut w, SimCommand::SetStrength { unit: units[1], strength: Fixed::ONE });
    w.distribute_damage(&units[..2], Fixed::from_int(3), Fixed::from_milli(10));
    assert_eq!((strength(&w, units[0]).raw(), strength(&w, units[1]).raw()), (2000 - 7, 1000 - 3));
}

#[test]
fn one_tick_of_combat_without_spread_matches_the_formula() {
    let mut w = load(Some(NO_SPREAD), None);
    let (a, b) = start_battle(&mut w);
    // 開始した tick (3) では解決済みでない (解決は移動より前)。次の tick で 1 回解決。
    assert_eq!((strength(&w, a), strength(&w, b)), (Fixed::from_int(100), Fixed::from_int(100)));
    w.step();
    // D_def = 100 × 0.01 = 1、D_att = 100 × 0.01 × 1.25 = 1.25。
    assert_eq!(strength(&w, a), Fixed::from_milli(98_750));
    assert_eq!(strength(&w, b), Fixed::from_int(99));
}

#[test]
fn destroyed_unit_is_removed_and_battle_ends() {
    let mut w = load(Some(NO_SPREAD), None);
    let (a, b) = start_battle(&mut w);
    apply(&mut w, SimCommand::SetStrength { unit: b, strength: Fixed::from_milli(500) });
    let ev = w.step();
    assert!(ev.contains(&WorldEvent::UnitDestroyed { unit: b, battle: BattleId(1) }));
    assert_eq!(ended(&ev), vec![(BattleId(1), Some(BattleSide::Attacker))]);
    assert!(w.unit(b).is_none());
    // 同じ tick の (3) で攻撃側は戦場へ入る。
    assert_eq!(loc(&w, a), p(4));
    assert_eq!(controller(&w, 4), AAA);
}

#[test]
fn defender_retreats_to_first_safe_neighbor_or_is_destroyed() {
    let mut w = no_damage();
    let (_a, b) = start_battle(&mut w);
    set_strength(&mut w, b, 25);
    let ev = w.step();
    assert!(ev.contains(&WorldEvent::UnitRetreated { unit: b, from: p(4), to: p(5) }), "{ev:?}");
    assert_eq!(loc(&w, b), p(5));
    assert!(!moving(&w, b));
    assert_eq!(ended(&ev), vec![(BattleId(1), Some(BattleSide::Attacker))]);

    // 退却先 (自陣営の支配で敵対ユニットなし) が無ければ壊滅。
    let mut w = no_damage();
    let (_a, b) = start_battle(&mut w);
    spawn(&mut w, AAA, 5); // P5 に敵対ユニット。P3 は AAA の支配。
    set_strength(&mut w, b, 25);
    let ev = w.step();
    assert!(ev.contains(&WorldEvent::UnitDestroyed { unit: b, battle: BattleId(1) }));
    assert!(w.unit(b).is_none());
}

#[test]
fn attacker_retreat_cancels_movement_and_stays() {
    let mut w = no_damage();
    let (a, b) = start_battle(&mut w);
    set_strength(&mut w, a, 29);
    let ev = w.step();
    assert!(ev.contains(&WorldEvent::UnitRetreated { unit: a, from: p(4), to: p(3) }));
    assert_eq!(loc(&w, a), p(3));
    assert!(!moving(&w, a));
    assert_eq!(ended(&ev), vec![(BattleId(1), Some(BattleSide::Defender))]);
    assert!(w.unit(b).is_some());
}

#[test]
fn retreat_of_a_unit_in_two_battles_removes_it_from_both() {
    let mut w = no_damage();
    let (a, b) = start_battle(&mut w); // 戦闘 1: a (P3) が P4 を攻撃
    // 戦闘 2: P4 の BBB ユニット b2 が P3 の a を攻撃 (a は戦闘 2 の防御側を兼ねる)。
    let b2 = spawn(&mut w, BBB, 4);
    mv(&mut w, b2, 2).unwrap();
    steps(&mut w, 3);
    let second = w.battle_at(p(3)).expect("戦闘 2");
    assert_eq!((second.id, second.attackers.clone(), second.defenders.clone()), (BattleId(2), vec![b2], vec![a]));
    assert_eq!(w.battle_at(p(4)).unwrap().defenders, vec![b, b2], "b2 は戦闘 1 の防御側でもある");

    set_strength(&mut w, a, 20);
    let ev = w.step();
    // 戦闘 1 の解決で a が (攻撃側として) 退却 → 戦闘 2 からも外れ、戦闘 2 はその場で攻撃側 (b2) の勝ち。
    assert!(ev.contains(&WorldEvent::UnitRetreated { unit: a, from: p(4), to: p(3) }));
    assert_eq!(
        ended(&ev),
        vec![(BattleId(2), Some(BattleSide::Attacker)), (BattleId(1), Some(BattleSide::Defender))]
    );
    assert!(w.attacking_battle(a).is_none());
    assert!(w.battle(BattleId(1)).is_none() && w.battle(BattleId(2)).is_none());
    // 勝った b2 は同じ tick の移動処理で、まだ P3 に留まっている a へ改めて攻撃をかける (戦闘 3)。
    let third = w.battle_at(p(3)).unwrap();
    assert_eq!((third.id, third.attackers.clone(), third.defenders.clone()), (BattleId(3), vec![b2], vec![a]));
}

#[test]
fn rng_is_drawn_twice_per_resolved_battle_regardless_of_the_situation() {
    let run = |strength_b: i64| {
        let mut w = load(None, None);
        let (_a, b) = start_battle(&mut w);
        set_strength(&mut w, b, strength_b);
        let before = w.rng().clone();
        w.step();
        (before, w.rng().state(), w.battles().len())
    };
    let (mut before, after_full, n_full) = run(100);
    let (_, after_weak, n_weak) = run(40);
    assert_eq!((n_full, n_weak), (1, 1));
    assert_eq!(after_full, after_weak, "戦況 (兵力) が違っても乱数の消費は同じ");
    before.next_u64();
    before.next_u64();
    assert_eq!(before.state(), after_full, "1 戦闘につき 2 回");
}

#[test]
fn peace_ends_battles_without_damage() {
    let mut w = no_damage();
    let (a, b) = start_battle(&mut w);
    let ev = apply(&mut w, SimCommand::MakePeace { a: AAA, b: BBB, terms: Default::default() });
    assert_eq!(ended(&ev), vec![(BattleId(1), None)]);
    assert!(w.battles().is_empty());
    assert_eq!((strength(&w, a), strength(&w, b)), (Fixed::from_int(100), Fixed::from_int(100)));
    // 攻撃側は自領にいるので M3b の戦争終了処理では取り消されず、次の進入判定で止まる。
    let ev = steps(&mut w, 1);
    assert!(ev.iter().any(|e| matches!(e, WorldEvent::UnitMoveBlocked { reason: MoveBlockReason::CannotEnter, .. })));
}

#[test]
fn disband_and_annex_remove_units_from_battles() {
    let mut w = no_damage();
    let (a, _b) = start_battle(&mut w);
    let ev = apply(&mut w, SimCommand::DisbandUnit { unit: a });
    assert_eq!(ended(&ev), vec![(BattleId(1), Some(BattleSide::Defender))]);

    let mut w = no_damage();
    let (_a, b) = start_battle(&mut w);
    let ev = apply(&mut w, SimCommand::Annex { target: BBB, by: AAA });
    assert_eq!(ended(&ev), vec![(BattleId(1), None)], "戦争の自動終了で終わる");
    assert!(ev.contains(&WorldEvent::UnitDisbanded { unit: b }));
    assert!(w.battles().is_empty());
}

#[test]
fn side_change_by_set_parent_prunes_battles() {
    // BBB が AAA の傀儡になると (戦争が自動終了し) 戦闘も終わる。
    let mut w = no_damage();
    start_battle(&mut w);
    let ev = apply(&mut w, SimCommand::SetParent { realm: BBB, parent: Some(AAA) });
    assert_eq!(ended(&ev), vec![(BattleId(1), None)]);
    // 第三国 DDD の攻撃側が、宗主 (AAA) の付け替えで BBB と同じ陣営になったら戦闘から外れる。
    let mut w = no_damage();
    let (a, _b) = start_battle(&mut w);
    war(&mut w, DDD, BBB);
    let d = spawn(&mut w, DDD, 5);
    mv(&mut w, d, 4).unwrap();
    steps(&mut w, 3);
    assert_eq!(w.battle_at(p(4)).unwrap().attackers, vec![a, d]);
    apply(&mut w, SimCommand::SetParent { realm: DDD, parent: Some(BBB) });
    let battle = w.battle_at(p(4)).unwrap();
    assert_eq!(battle.attackers, vec![a]);
    assert!(!w.in_battle(d));
}

#[test]
fn units_recover_once_a_day_only_outside_battle_in_own_territory() {
    let mut w = no_damage();
    let home = spawn(&mut w, AAA, 1);
    let abroad = spawn(&mut w, AAA, 6); // BBB 領 (戦争なし)
    let (a, b) = start_battle(&mut w);
    for u in [home, abroad, a, b] {
        set_strength(&mut w, u, 50);
    }
    // tick 3 → 24 で日付が変わる。
    steps(&mut w, 20);
    assert_eq!(strength(&w, home), Fixed::from_int(50));
    w.step();
    assert_eq!(w.clock().tick, 24);
    assert_eq!(strength(&w, home), Fixed::from_int(55));
    assert_eq!(strength(&w, abroad), Fixed::from_int(50), "自陣営の支配下でない");
    assert_eq!(strength(&w, a), Fixed::from_int(50), "戦闘中");
    assert_eq!(strength(&w, b), Fixed::from_int(50), "戦闘中");
    // 上限で止まる。一括進行 (step_n) でも 1 tick ずつと同じ。
    apply(&mut w, SimCommand::MakePeace { a: AAA, b: BBB, terms: Default::default() });
    apply(&mut w, SimCommand::StopUnit { unit: a });
    let mut bulk = w.clone();
    for _ in 0..(24 * 12) {
        w.step();
    }
    bulk.step_n(24 * 12).unwrap();
    assert_eq!(strength(&w, home), Fixed::from_int(100));
    assert_eq!(strength(&w, a), Fixed::from_int(100));
    assert_eq!(w.state_hash(), bulk.state_hash());
    assert_eq!(w.units(), bulk.units());
}

#[test]
fn units_json_strength_is_loaded_validated_and_hashed() {
    let units = r#"[{"owner":"AAA","province":1,"strength":40},{"owner":"BBB","province":4}]"#;
    let w = load(None, Some(units));
    assert_eq!(strength(&w, UnitId(1)), Fixed::from_int(40));
    assert_eq!(strength(&w, UnitId(2)), Fixed::from_int(100));
    let plain = load(None, Some(r#"[{"owner":"AAA","province":1},{"owner":"BBB","province":4}]"#));
    assert_ne!(w.data_hash(), plain.data_hash());
    for bad in ["101", "0", "-1"] {
        let json = units.replace("40", bad);
        let err = World::load_from_dir(write_strip(None, Some(&json))).unwrap_err();
        assert!(matches!(err, crate::types::LoadError::InvalidUnitStrength { index: 0, .. }), "{bad}: {err}");
    }
    // 上限を上げれば 150 も可。
    let w = load(
        Some(r#"{ "rules": { "unit_speed": 500, "unit_max_strength": 200 } }"#),
        Some(&units.replace("40", "150")),
    );
    assert_eq!(strength(&w, UnitId(1)), Fixed::from_int(150));
    assert_eq!(strength(&w, UnitId(2)), Fixed::from_int(200));
}

#[test]
fn set_strength_is_validated() {
    let mut w = no_damage();
    let u = spawn(&mut w, AAA, 1);
    for bad in [0, 101, -3] {
        assert!(w
            .apply_command(SimCommand::SetStrength { unit: u, strength: Fixed::from_int(bad) })
            .is_err());
    }
    assert!(w
        .apply_command(SimCommand::SetStrength { unit: UnitId(99), strength: Fixed::ONE })
        .is_err());
}

#[test]
fn state_hash_covers_strength_and_battles() {
    let mut w = no_damage();
    let u = spawn(&mut w, AAA, 1);
    let h0 = w.state_hash();
    set_strength(&mut w, u, 99);
    assert_ne!(w.state_hash(), h0);
    let h1 = w.state_hash();
    start_battle(&mut w);
    let mut other = w.clone();
    other.battles[0].start_tick += 1;
    assert_ne!(other.state_hash(), w.state_hash());
    let mut other = w.clone();
    other.next_battle_id += 1;
    assert_ne!(other.state_hash(), w.state_hash());
    assert_ne!(w.state_hash(), h1);
}

/// 既定値 (ばらつき込み) での決着までの tick 数。`attackers` 体が P3 から P4 の `defenders` 体を攻撃する。
fn battle_duration(attackers: usize, defenders: usize, seed: u64) -> (u64, Option<BattleSide>) {
    let mut w = load(None, None);
    w.reseed(seed);
    war(&mut w, AAA, BBB);
    let atk: Vec<UnitId> = (0..attackers).map(|_| spawn(&mut w, AAA, 3)).collect();
    for _ in 0..defenders {
        spawn(&mut w, BBB, 4);
    }
    for &a in &atk {
        mv(&mut w, a, 5).unwrap();
    }
    let mut start = None;
    for _ in 0..2000 {
        for e in w.step() {
            match e {
                WorldEvent::BattleStarted { .. } => start = Some(w.clock().tick),
                WorldEvent::BattleEnded { winner, .. } => {
                    return (w.clock().tick - start.unwrap(), winner);
                }
                _ => {}
            }
        }
    }
    panic!("決着しない");
}

#[test]
fn default_rules_settle_one_on_one_in_about_three_days_and_two_on_one_in_under_two() {
    // tick_unit = hour。同兵力 1 対 1 は防御側 (攻撃側が退却) の勝ちで 76〜82 tick (約 3.2〜3.4 日)、
    // 2 対 1 (攻撃側 2) は攻撃側の勝ちで 38〜41 tick (約 1.6 日)。seed 0..20 で実測。
    for seed in 0..8 {
        let (ticks, winner) = battle_duration(1, 1, seed);
        assert_eq!(winner, Some(BattleSide::Defender), "seed {seed}");
        assert!((72..=84).contains(&ticks), "1v1 seed {seed}: {ticks} tick");
        let (ticks2, winner2) = battle_duration(2, 1, seed);
        assert_eq!(winner2, Some(BattleSide::Attacker), "seed {seed}");
        assert!((36..=42).contains(&ticks2), "2v1 seed {seed}: {ticks2} tick");
    }
    // 代表値 (seed 0) を固定する。
    assert_eq!(battle_duration(1, 1, 0), (77, Some(BattleSide::Defender)));
    assert_eq!(battle_duration(2, 1, 0), (39, Some(BattleSide::Attacker)));
}

fn multi_battle_run(w: &mut World) -> (Vec<u64>, ReplayLog) {
    let mut rec = ReplayRecorder::start(w, 11);
    let cmds: Vec<(u64, SimCommand)> = vec![
        (0, SimCommand::DeclareWar { a: AAA, b: BBB }),
        (0, SimCommand::DeclareWar { a: DDD, b: CCC }),
        (0, SimCommand::SpawnUnit { owner: AAA, province: p(3), unit_type: None }), // 1
        (0, SimCommand::SpawnUnit { owner: AAA, province: p(3), unit_type: None }), // 2
        (0, SimCommand::SpawnUnit { owner: BBB, province: p(4), unit_type: None }), // 3
        (0, SimCommand::SpawnUnit { owner: CCC, province: p(7), unit_type: None }), // 4
        (0, SimCommand::SpawnUnit { owner: DDD, province: p(8), unit_type: None }), // 5
        (0, SimCommand::MoveUnit { unit: UnitId(1), to: p(6) }),
        (0, SimCommand::MoveUnit { unit: UnitId(5), to: p(7) }),
        (2, SimCommand::MoveUnit { unit: UnitId(2), to: p(5) }),
        (10, SimCommand::SetStrength { unit: UnitId(5), strength: Fixed::from_int(80) }),
        (60, SimCommand::SpawnUnit { owner: BBB, province: p(5), unit_type: None }),
        (61, SimCommand::MoveUnit { unit: UnitId(6), to: p(3) }),
    ];
    let mut hashes = Vec::new();
    let mut i = 0;
    for tick in 0..200u64 {
        while i < cmds.len() && cmds[i].0 == tick {
            rec.apply(w, cmds[i].1.clone()).unwrap();
            i += 1;
        }
        w.step();
        hashes.push(w.state_hash());
    }
    (hashes, rec.finish(w))
}

#[test]
fn simultaneous_battles_are_deterministic_and_replayable() {
    let dir = write_strip(None, None);
    let mut w1 = World::load_from_dir(&dir).unwrap();
    let mut w2 = World::load_from_dir(&dir).unwrap();
    let (h1, log1) = multi_battle_run(&mut w1);
    let (h2, log2) = multi_battle_run(&mut w2);
    assert_eq!(h1, h2);
    assert_eq!(log1.to_json_pretty(), log2.to_json_pretty());
    assert!(log1.to_json_pretty().contains("\"kind\": \"set_strength\""));
    let mut fresh = World::load_from_dir(&dir).unwrap();
    let outcome = ReplayLog::run(&mut fresh, &ReplayLog::from_json(&log1.to_json_pretty()).unwrap()).unwrap();
    assert_eq!(outcome.end_state_hash, log1.end_state_hash);
    assert_eq!(fresh.units(), w1.units());
    assert_eq!(fresh.battles(), w1.battles());
    // 2 つの戦闘 (P4 と P7) が同時に進んでいた。
    assert!(w1.next_battle_id() >= 3, "{}", w1.next_battle_id());
}

/// ばらつき 0・防御側の補正 `bonus` のルールで、兵力上限の部隊 `attackers` 体が P3 から P4 の
/// `defenders` 体を攻撃したときの勝者。
fn duel_without_spread(bonus: &str, attackers: usize, defenders: usize) -> Option<BattleSide> {
    let rules = format!(
        r#"{{ "rules": {{ "unit_speed": 500, "combat_spread_permille": 0, "defender_bonus": {bonus} }} }}"#
    );
    let mut w = load(Some(&rules), None);
    war(&mut w, AAA, BBB);
    let atk: Vec<UnitId> = (0..attackers).map(|_| spawn(&mut w, AAA, 3)).collect();
    for _ in 0..defenders {
        spawn(&mut w, BBB, 4);
    }
    for &a in &atk {
        mv(&mut w, a, 5).unwrap();
    }
    for _ in 0..20_000 {
        if let Some(&(_, winner)) = ended(&w.step()).first() {
            return winner;
        }
    }
    panic!("決着しない");
}

#[test]
fn required_attack_strength_is_the_win_boundary_without_spread() {
    use crate::combat::{attack_outlook, required_attack_strength, AttackOutlook};
    // (defender_bonus, 勝てる最小に近い攻撃側の部隊数, 防御側の部隊数, 1 つ少ない攻撃側の部隊数, 防御側)。
    // 兵力上限の部隊だけなので退却の閾値は両陣営とも初期兵力に比例し、勝敗は A > √b·D で決まる。
    let cases = [
        ("1.2", (11, 10), (12, 11)),  // √1.2 ≈ 1.0954: 1.1 は勝ち、1.0909 は負け
        ("1.25", (9, 8), (10, 9)),    // √1.25 ≈ 1.1180: 1.125 は勝ち、1.111 は負け
        ("1.5", (5, 4), (11, 9)),     // √1.5 ≈ 1.2247: 1.25 は勝ち、1.2222 は負け
    ];
    for (bonus, (wa, wd), (la, ld)) in cases {
        let w = load(
            Some(&format!(
                r#"{{ "rules": {{ "unit_speed": 500, "combat_spread_permille": 0, "defender_bonus": {bonus} }} }}"#
            )),
            None,
        );
        let rules = &w.scenario().rules;
        let full = |n: usize| rules.unit_max_strength().mul_int(n as i64);
        // 関数の判定 (攻撃予測と AI が使う) と、実際の戦闘の結果が一致する。
        assert!(full(wa) >= required_attack_strength(full(wd), rules), "bonus {bonus}");
        assert_eq!(attack_outlook(full(wa), full(wd), rules), AttackOutlook::Favorable);
        assert_eq!(duel_without_spread(bonus, wa, wd), Some(BattleSide::Attacker), "bonus {bonus} {wa}v{wd}");
        assert!(full(la) < required_attack_strength(full(ld), rules), "bonus {bonus}");
        assert_ne!(attack_outlook(full(la), full(ld), rules), AttackOutlook::Favorable);
        assert_eq!(duel_without_spread(bonus, la, ld), Some(BattleSide::Defender), "bonus {bonus} {la}v{ld}");
    }
}

#[test]
fn required_attack_strength_is_sqrt_of_the_defender_bonus_and_monotonic() {
    use crate::combat::required_attack_strength;
    let w = load(Some(r#"{ "rules": { "defender_bonus": 1.5 } }"#), None);
    let rules = &w.scenario().rules;
    // 100 × √1.5 = 122.4744… → 切り上げで 122.475。
    assert_eq!(required_attack_strength(Fixed::from_int(100), rules), Fixed::from_milli(122_475));
    assert_eq!(required_attack_strength(Fixed::ZERO, rules), Fixed::ZERO);
    assert_eq!(required_attack_strength(Fixed::from_int(-5), rules), Fixed::ZERO);
    let mut prev = Fixed::ZERO;
    for d in (0..5000).step_by(37) {
        let need = required_attack_strength(Fixed::from_milli(d), rules);
        assert!(need >= prev && need >= Fixed::from_milli(d));
        prev = need;
    }
    // 補正 1 (補正なし) なら守備兵力そのもの。
    let w = load(Some(r#"{ "rules": { "defender_bonus": 1 } }"#), None);
    assert_eq!(required_attack_strength(Fixed::from_int(321), &w.scenario().rules), Fixed::from_int(321));
}
