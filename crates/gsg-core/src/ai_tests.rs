//! `ai.rs` (決定論 NPC AI) の単体テスト。
//!
//! 帯状マップ (`units_tests.rs`):
//! ```text
//! P1 P2 P3 | P4 P5 P6 | P7 | P8   (AAA | BBB | CCC | DDD、陸 8。P9 海、P10 通行不可 (BBB 領))
//! ```
//! と、日本地図 (`assets/` を一時ディレクトリへ写してルールだけ足したもの。`assets/` 自体は変えない)。

use std::path::Path;

use super::{decide_daily, unit_needs_orders, AiOrder};
use crate::command::SimCommand;
use crate::fixed::Fixed;
use crate::replay::{ReplayLog, ReplayRecorder};
use crate::save::{SaveError, WorldSave};
use crate::test_support::assert_save_load_trajectory_eq;
use crate::types::{BattleId, CommandError, LoadError, RealmId, StateId, UnitId, WorldEvent};
use crate::units::tests::{apply, mv, p, spawn, war, write_strip, AAA, BBB, CCC, DDD};
use crate::world::World;
use crate::STATE_HASH_VERSION;

const DAY: u64 = 24;

/// 資源・編成・勝敗のルール (日本地図の対局用)。
const MATCH_RULES: &str = r#""initial_stockpile": 100, "max_stockpile": 1000,
    "base_daily_income": 2, "province_daily_income": 1, "reinforce_cost_per_strength": "0.2",
    "recruit_cost": 60, "recruit_initial_strength": 60,
    "victory_land_ratio": "0.75", "max_days": 720, "ai_declare_war": true"#;

/// 日本地図 (`assets/`) を一時ディレクトリへ写し、`scenario.json` の `rules` を差し替える。
fn japan_with_rules(rules: &str, seed: u64) -> World {
    let dir = crate::test_support::TempDir::new("gsg_ai_test");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::create_dir_all(dir.join("map")).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    for f in ["realms.json", "states.json", "provinces.json", "adjacencies.json", "units.json"] {
        std::fs::copy(src.join("data").join(f), dir.join("data").join(f)).unwrap();
    }
    std::fs::copy(src.join("map/japan_provinces.png"), dir.join("map/japan_provinces.png")).unwrap();
    std::fs::write(
        dir.join("data/scenario.json"),
        format!(r#"{{ "seed": {seed}, "rules": {{ {rules} }} }}"#),
    )
    .unwrap();
    World::load_from_dir(dir).unwrap()
}

/// 帯状マップに `rules` を足したもの (`unit_speed` は 500)。
fn strip_with(rules: &str, units: Option<&str>) -> World {
    let scenario = format!(
        r#"{{ "rules": {{ "unit_speed": 500 {}{} }} }}"#,
        if rules.is_empty() { "" } else { "," },
        rules
    );
    World::load_from_dir(write_strip(Some(&scenario), units)).unwrap()
}

fn set_ai(w: &mut World, realm: RealmId, enabled: bool) -> Vec<WorldEvent> {
    apply(w, SimCommand::SetRealmAi { realm, enabled })
}

fn all_ai(w: &mut World) {
    let realms: Vec<RealmId> = w.realms.iter().skip(1).map(|r| r.id).collect();
    for r in realms {
        set_ai(w, r, true);
    }
}

fn steps(w: &mut World, n: u64) -> Vec<WorldEvent> {
    let mut events = Vec::new();
    for _ in 0..n {
        events.extend(w.step());
    }
    events
}

fn failures(events: &[WorldEvent]) -> Vec<&WorldEvent> {
    events
        .iter()
        .filter(|e| matches!(e, WorldEvent::AiCommandFailed { .. }))
        .collect()
}

fn count(events: &[WorldEvent], pred: impl Fn(&WorldEvent) -> bool) -> usize {
    events.iter().filter(|e| pred(e)).count()
}

fn order_of(w: &World, unit: UnitId) -> Option<AiOrder> {
    w.ai_orders().get(&unit).copied()
}

// ---- SetRealmAi・初期指定・ルール ----

#[test]
fn set_realm_ai_toggles_reports_and_rejects_reserved_or_unknown_realms() {
    let mut w = strip_with("", None);
    assert!(w.ai_realms().is_empty(), "既定では AI 担当なし");
    let r = w
        .apply_command(SimCommand::SetRealmAi { realm: BBB, enabled: true })
        .unwrap();
    assert_eq!(r.events, vec![WorldEvent::RealmAiChanged { realm: BBB, enabled: true }]);
    assert!(r.message.contains("AI 担当"), "{}", r.message);
    assert!(w.is_ai(BBB) && !w.is_ai(AAA));
    // 同じ指定は変更なし (イベントなし)。
    assert!(set_ai(&mut w, BBB, true).is_empty());
    assert!(matches!(
        w.apply_command(SimCommand::SetRealmAi { realm: RealmId(0), enabled: true }),
        Err(CommandError::ReservedRealm)
    ));
    assert!(matches!(
        w.apply_command(SimCommand::SetRealmAi { realm: RealmId(9), enabled: true }),
        Err(CommandError::UnknownRealm(_))
    ));
    assert_eq!(
        set_ai(&mut w, BBB, false),
        vec![WorldEvent::RealmAiChanged { realm: BBB, enabled: false }]
    );
    assert!(w.ai_realms().is_empty());

    // リプレイ用の JSON 表現。
    let json = serde_json::to_string(&SimCommand::SetRealmAi { realm: BBB, enabled: true }).unwrap();
    assert_eq!(json, r#"{"kind":"set_realm_ai","realm":2,"enabled":true}"#);
}

#[test]
fn disabling_ai_forgets_the_orders_of_that_realms_units() {
    let mut w = strip_with("", None);
    let u = spawn(&mut w, AAA, 1);
    set_ai(&mut w, AAA, true);
    war(&mut w, AAA, BBB);
    steps(&mut w, DAY);
    assert!(order_of(&w, u).is_some(), "AI が移動命令を出して記憶している");
    set_ai(&mut w, AAA, false);
    assert!(order_of(&w, u).is_none());
    assert!(w.unit(u).unwrap().movement.is_some(), "移動自体は続く");
}

#[test]
fn realms_json_ai_flag_sets_initial_ai_realms_and_is_hashed_only_when_true() {
    let realms = |ai_bbb: &str| {
        format!(
            r#"[{{"tag":"AAA","name":"Alpha","color":[200,0,0]}},
                {{"tag":"BBB","name":"Beta","color":[0,200,0]{ai_bbb}}},
                {{"tag":"CCC","name":"Gamma","color":[0,0,200]}},
                {{"tag":"DDD","name":"Delta","color":[200,200,0]}}]"#
        )
    };
    let load = |ai_bbb: &str| {
        let dir = write_strip(None, None);
        std::fs::write(dir.join("data/realms.json"), realms(ai_bbb)).unwrap();
        World::load_from_dir(dir).unwrap()
    };
    let plain = load("");
    let explicit_false = load(r#","ai":false"#);
    let with_ai = load(r#","ai":true"#);
    assert!(plain.ai_realms().is_empty() && explicit_false.ai_realms().is_empty());
    assert_eq!(with_ai.ai_realms().iter().copied().collect::<Vec<_>>(), vec![BBB]);
    assert_eq!(plain.data_hash(), explicit_false.data_hash());
    assert_ne!(plain.data_hash(), with_ai.data_hash());
    assert_ne!(plain.state_hash(), with_ai.state_hash(), "ai_realms は state_hash の対象");

    // リロードで初期指定に戻る (ユニット・戦争と同じく新しいデータの初期状態)。
    let mut reloaded = with_ai.clone();
    set_ai(&mut reloaded, AAA, true);
    let dir = write_strip(None, None);
    std::fs::write(dir.join("data/realms.json"), realms(r#","ai":true"#)).unwrap();
    reloaded.reload_from_dir(dir).unwrap();
    assert_eq!(reloaded.ai_realms().iter().copied().collect::<Vec<_>>(), vec![BBB]);
}

#[test]
fn ai_rules_are_validated_and_part_of_data_hash_only_when_specified() {
    let base = strip_with("", None);
    for rules in [
        r#""ai_declare_war": true"#,
        r#""ai_declare_war": false"#,
        r#""ai_war_strength_ratio": 2"#,
        r#""ai_attack_ratio": "1.5""#,
        r#""ai_reserve_stockpile": 30"#,
    ] {
        assert_ne!(strip_with(rules, None).data_hash(), base.data_hash(), "{rules}");
    }
    for (rules, key) in [
        (r#""ai_war_strength_ratio": 0"#, "ai_war_strength_ratio"),
        (r#""ai_attack_ratio": -1"#, "ai_attack_ratio"),
        (r#""ai_reserve_stockpile": -1"#, "ai_reserve_stockpile"),
    ] {
        let scenario = format!(r#"{{ "rules": {{ {rules} }} }}"#);
        let err = World::load_from_dir(write_strip(Some(&scenario), None)).unwrap_err();
        assert!(matches!(err, LoadError::InvalidRule { key: k, .. } if k == key), "{err}");
    }
}

#[test]
fn ai_state_is_part_of_state_hash() {
    let base = strip_with("", None);
    let mut ai = base.clone();
    set_ai(&mut ai, CCC, true);
    assert_ne!(base.state_hash(), ai.state_hash());
    let mut ordered = ai.clone();
    ordered.ai_orders.insert(UnitId(1), AiOrder { target: p(2), attack: false, battle: None });
    assert_ne!(ai.state_hash(), ordered.state_hash());
    let mut attack = ai.clone();
    attack.ai_orders.insert(UnitId(1), AiOrder { target: p(2), attack: true, battle: None });
    assert_ne!(ordered.state_hash(), attack.state_hash());
    // ハッシュ対象を増やしたので版も上がっている (値は定数参照のみで書く)。
    assert_eq!(ai.to_save().state_hash_version, STATE_HASH_VERSION);
}

// ---- 目標が無効になる条件 ----

#[test]
fn idle_units_need_orders_but_battle_defenders_hold_their_ground() {
    let mut w = strip_with("", None);
    let a = spawn(&mut w, AAA, 3);
    let b = spawn(&mut w, BBB, 4);
    assert!(unit_needs_orders(&w, a), "止まっているユニット");
    assert!(!unit_needs_orders(&w, UnitId(99)), "存在しないユニット");
    war(&mut w, AAA, BBB);
    mv(&mut w, a, 4).unwrap();
    steps(&mut w, 3); // P3 → P4 の辺コストに達して戦闘開始
    assert!(w.attacking_battle(a).is_some() && w.defending_battle(b).is_some());
    assert!(!unit_needs_orders(&w, b), "戦闘の防御側は動かさない");
    assert!(!unit_needs_orders(&w, a), "記憶のない移動 (プレイヤーの命令) は維持する");
}

#[test]
fn moving_units_are_re_decided_only_when_their_target_became_invalid() {
    let mut w = strip_with("", None);
    let a = spawn(&mut w, AAA, 3);
    war(&mut w, AAA, BBB);
    mv(&mut w, a, 5).unwrap();
    let attack = AiOrder { target: p(5), attack: true, battle: None };
    w.ai_orders.insert(a, attack);
    assert!(!unit_needs_orders(&w, a), "有効な攻撃目標");
    // `decide_daily` が新しい命令を出すか (= 再判断されたか)。
    let re_decided = |w: &World, unit: UnitId| {
        decide_daily(w, AAA).iter().any(|c| {
            matches!(c, SimCommand::MoveUnit { unit: u, .. } | SimCommand::StopUnit { unit: u } if *u == unit)
        })
    };
    assert!(!re_decided(&w, a), "有効な目標の移動中のユニットには命令を出さない");

    // 行き先が自陣営の支配になった (占領済み)。
    let mut captured = w.clone();
    apply(&mut captured, SimCommand::SetController { province: p(5), realm: AAA });
    assert!(unit_needs_orders(&captured, a));
    assert!(re_decided(&captured, a));
    // 記憶が攻撃でなければ、自陣営の支配地への移動は有効のまま。
    let mut garrison = captured.clone();
    garrison.ai_orders.insert(a, AiOrder { attack: false, ..attack });
    assert!(!unit_needs_orders(&garrison, a));
    // 記憶の行き先が今の経路の終点と違う (AI 以外が出し直した) なら記憶は使わない。
    let mut other = captured.clone();
    other.ai_orders.insert(a, AiOrder { target: p(6), ..attack });
    assert!(!unit_needs_orders(&other, a));

    // 行き先に入れなくなった (講和)。講和で移動は取り消されるので、取り消されない位置で確認する。
    let mut peace = w.clone();
    let home = spawn(&mut peace, AAA, 1);
    mv(&mut peace, home, 5).unwrap();
    peace.ai_orders.insert(home, attack);
    apply(&mut peace, SimCommand::MakePeace { a: AAA, b: BBB, terms: Default::default() });
    assert!(peace.unit(home).unwrap().movement.is_some(), "自領内なので移動は残る");
    assert!(unit_needs_orders(&peace, home), "can_enter が偽");
    assert!(re_decided(&peace, home));

    // 向かっていた戦闘が終わり、行き先がもう敵地でない。
    let mut ended = w.clone();
    let reinforce = spawn(&mut ended, AAA, 1);
    mv(&mut ended, reinforce, 3).unwrap();
    let to_battle = AiOrder { target: p(3), attack: false, battle: Some(BattleId(42)) };
    ended.ai_orders.insert(reinforce, to_battle);
    assert!(unit_needs_orders(&ended, reinforce), "戦闘 42 は無く、P3 は自領");
    assert!(re_decided(&ended, reinforce));
    // 行き先がまだ敵地なら (攻撃の続き) 有効のまま。
    ended.ai_orders.insert(a, AiOrder { battle: Some(BattleId(42)), ..attack });
    assert!(!unit_needs_orders(&ended, a));

    // 移動の取り消し・停止 (`StopUnit`) → 止まっているので再判断。
    let mut stopped = w.clone();
    apply(&mut stopped, SimCommand::StopUnit { unit: a });
    assert!(unit_needs_orders(&stopped, a));
}

#[test]
fn blocked_and_retreated_units_are_re_decided() {
    // 中立国 CCC 領 (P7) を通る経路が、途中で入れなくなって止められる (`UnitMoveBlocked`)。
    let mut w = strip_with("", None);
    let u = spawn(&mut w, BBB, 6);
    war(&mut w, BBB, CCC);
    mv(&mut w, u, 7).unwrap();
    w.ai_orders.insert(u, AiOrder { target: p(7), attack: true, battle: None });
    apply(&mut w, SimCommand::MakePeace { a: BBB, b: CCC, terms: Default::default() });
    // P6 は自領なので移動は残るが、行き先 P7 には入れない。
    assert!(unit_needs_orders(&w, u));
    let events = steps(&mut w, 4);
    assert!(events.iter().any(|e| matches!(e, WorldEvent::UnitMoveBlocked { unit, .. } if *unit == u)));
    assert!(w.unit(u).unwrap().movement.is_none() && unit_needs_orders(&w, u));

    // 退却した攻撃側は移動が取り消されて止まる。
    let mut w = strip_with(r#""retreat_threshold": "0.9""#, None);
    let a = spawn(&mut w, AAA, 3);
    spawn(&mut w, BBB, 4);
    war(&mut w, AAA, BBB);
    mv(&mut w, a, 4).unwrap();
    w.ai_orders.insert(a, AiOrder { target: p(4), attack: true, battle: None });
    let events = steps(&mut w, 40);
    assert!(events.iter().any(|e| matches!(e, WorldEvent::UnitRetreated { unit, .. } if *unit == a)));
    assert!(unit_needs_orders(&w, a));
}

#[test]
fn units_with_valid_targets_are_not_re_ordered_on_the_next_day() {
    // AAA (AI) の 2 部隊が BBB 領へ向かう。翌日の判断で、目標が有効な移動中のユニットに命令は出ない。
    let mut w = World::load_from_dir(write_strip(Some(r#"{ "rules": { "unit_speed": 100 } }"#), None)).unwrap();
    let a1 = spawn(&mut w, AAA, 1);
    let a2 = spawn(&mut w, AAA, 2);
    set_ai(&mut w, AAA, true);
    war(&mut w, AAA, BBB);
    let day1 = steps(&mut w, DAY);
    let ordered = |events: &[WorldEvent], u: UnitId| {
        events
            .iter()
            .any(|e| matches!(e, WorldEvent::UnitMoveOrdered { unit, .. } if *unit == u))
    };
    assert!(ordered(&day1, a1) && ordered(&day1, a2), "{day1:?}");
    assert!(failures(&day1).is_empty());
    let moving: Vec<UnitId> = [a1, a2]
        .into_iter()
        .filter(|&u| w.unit(u).unwrap().movement.is_some() && !unit_needs_orders(&w, u))
        .collect();
    assert!(!moving.is_empty(), "目標が有効なまま移動中のユニットがいる");
    let day2 = steps(&mut w, DAY);
    for u in moving {
        if !day2.iter().any(|e| matches!(e, WorldEvent::UnitArrived { unit, .. } | WorldEvent::UnitMoveBlocked { unit, .. } if *unit == u)) {
            assert!(!ordered(&day2, u), "ユニット {u} は経路を維持する: {day2:?}");
        }
    }
}

// ---- 判断の中身 ----

#[test]
fn ai_attacks_an_adjacent_empty_enemy_province_and_captures_it() {
    let mut w = strip_with("", None);
    let a = spawn(&mut w, AAA, 3);
    set_ai(&mut w, AAA, true);
    war(&mut w, AAA, BBB);
    let cmds = decide_daily(&w, AAA);
    assert_eq!(cmds, vec![SimCommand::MoveUnit { unit: a, to: p(4) }]);
    let events = steps(&mut w, DAY);
    assert!(failures(&events).is_empty());
    assert_eq!(order_of(&w, a), Some(AiOrder { target: p(4), attack: true, battle: None }));
    let events = steps(&mut w, 2 * DAY);
    assert!(events.iter().any(|e| matches!(
        e,
        WorldEvent::ProvinceControllerChanged { province, new_controller, .. }
            if *province == p(4) && *new_controller == AAA
    )));
}

#[test]
fn ai_without_targets_or_units_does_nothing_and_non_top_realms_are_not_evaluated() {
    let mut w = strip_with("", None);
    assert!(decide_daily(&w, AAA).is_empty(), "ユニットも資源もない");
    let a = spawn(&mut w, AAA, 1);
    // 平時: 他陣営との国境 (P3) へ集結する。
    assert_eq!(decide_daily(&w, AAA), vec![SimCommand::MoveUnit { unit: a, to: p(3) }]);
    // 傀儡は評価しない (宗主 BBB の陣営として判断される)。
    apply(&mut w, SimCommand::SetParent { realm: AAA, parent: Some(BBB) });
    assert!(decide_daily(&w, AAA).is_empty());
    assert!(decide_daily(&w, RealmId(0)).is_empty());
    assert!(decide_daily(&w, RealmId(99)).is_empty());
}

#[test]
fn top_realm_moves_ai_puppet_units_but_not_non_ai_puppet_units() {
    let mut w = strip_with("", None);
    apply(&mut w, SimCommand::SetParent { realm: AAA, parent: Some(BBB) });
    let puppet_unit = spawn(&mut w, AAA, 1);
    set_ai(&mut w, BBB, true);
    war(&mut w, BBB, CCC);
    let cmds = decide_daily(&w, BBB);
    assert!(
        !cmds.iter().any(|c| matches!(c, SimCommand::MoveUnit { unit, .. } if *unit == puppet_unit)),
        "AI 担当でない傀儡のユニットは動かさない: {cmds:?}"
    );
    set_ai(&mut w, AAA, true);
    let cmds = decide_daily(&w, BBB);
    assert!(
        cmds.iter().any(|c| matches!(c, SimCommand::MoveUnit { unit, .. } if *unit == puppet_unit)),
        "{cmds:?}"
    );
}

#[test]
fn ai_defends_a_threatened_border_before_garrisoning_a_quiet_one() {
    // AAA (AI) は P1..P3、BBB の大軍が P4 にいる。AAA の部隊は P3 (BBB と接する) を守りに行く。
    let mut w = strip_with("", None);
    let a = spawn(&mut w, AAA, 1);
    spawn(&mut w, BBB, 4);
    war(&mut w, AAA, BBB);
    assert_eq!(decide_daily(&w, AAA), vec![SimCommand::MoveUnit { unit: a, to: p(3) }]);
}

#[test]
fn ai_does_not_attack_without_a_chance_and_reinforces_its_own_attack() {
    // BBB の P4 に 3 部隊。AAA の 1 部隊 (兵力 100) では 300 × 1.2 に届かないので攻撃しない。
    let mut w = strip_with("", None);
    let a = spawn(&mut w, AAA, 2);
    for _ in 0..3 {
        spawn(&mut w, BBB, 4);
    }
    war(&mut w, AAA, BBB);
    let cmds = decide_daily(&w, AAA);
    assert!(!cmds.contains(&SimCommand::MoveUnit { unit: a, to: p(4) }), "{cmds:?}");

    // 既に始まっている攻撃戦闘へは増援する。
    let mut w = strip_with("", None);
    let attacker = spawn(&mut w, AAA, 3);
    let reserve = spawn(&mut w, AAA, 1);
    spawn(&mut w, BBB, 4);
    war(&mut w, AAA, BBB);
    mv(&mut w, attacker, 4).unwrap();
    steps(&mut w, 3);
    assert!(w.attacking_battle(attacker).is_some());
    let cmds = decide_daily(&w, AAA);
    assert!(cmds.contains(&SimCommand::MoveUnit { unit: reserve, to: p(4) }), "{cmds:?}");
}

#[test]
fn ai_recruits_once_a_day_near_the_front_keeping_the_reserve() {
    let rules = r#""initial_stockpile": 100, "recruit_cost": 40, "ai_reserve_stockpile": 30"#;
    let mut w = strip_with(rules, None);
    // 平時の前線 = 他陣営と接する P3。直接支配する P1..P3 のうち P3 が最も前線に近い。
    assert_eq!(
        decide_daily(&w, AAA),
        vec![SimCommand::RecruitUnit { owner: AAA, province: p(3), unit_type: None }]
    );
    // 敵ユニットが隣接する土地は安全でないので避ける (P2 が次に近い)。
    let mut threatened = w.clone();
    war(&mut threatened, AAA, BBB);
    spawn(&mut threatened, BBB, 4);
    let cmds = decide_daily(&threatened, AAA);
    assert_eq!(cmds.first(), Some(&SimCommand::RecruitUnit { owner: AAA, province: p(2), unit_type: None }));

    set_ai(&mut w, AAA, true);
    let events = steps(&mut w, DAY);
    assert_eq!(count(&events, |e| matches!(e, WorldEvent::UnitRecruited { .. })), 1, "1 日 1 部隊まで");
    assert_eq!(w.stockpile(AAA), Fixed::from_int(60));
    // 60 - 40 = 20 < 予備 30 なので、もう編成しない。
    let events = steps(&mut w, DAY);
    assert_eq!(count(&events, |e| matches!(e, WorldEvent::UnitRecruited { .. })), 0);
    assert!(failures(&events).is_empty());

    // 資源の仕組みが無効なら編成しない。
    assert!(decide_daily(&strip_with("", None), AAA).is_empty());
}

#[test]
fn ai_declares_war_only_when_enabled_and_strong_enough_on_the_weakest_neighbor() {
    // BBB (P4..P6) の隣は AAA (P1..P3) と CCC (P7)。
    let setup = |rules: &str, aaa: usize, ccc: usize| {
        let mut w = strip_with(rules, None);
        spawn(&mut w, BBB, 5);
        spawn(&mut w, BBB, 5);
        for _ in 0..aaa {
            spawn(&mut w, AAA, 1);
        }
        for _ in 0..ccc {
            spawn(&mut w, CCC, 7);
        }
        w
    };
    let declared = |w: &World| {
        decide_daily(w, BBB)
            .into_iter()
            .find(|c| matches!(c, SimCommand::DeclareWar { .. }))
    };
    // 無効 (既定) なら宣戦しない。
    assert_eq!(declared(&setup("", 0, 1)), None);
    // 200 >= 必要兵力(100) 111.8 × 1.35: 総兵力の小さい方 (AAA 0) を選ぶ。同じ兵力なら ID の小さい方。
    let on = r#""ai_declare_war": true"#;
    assert_eq!(declared(&setup(on, 0, 1)), Some(SimCommand::DeclareWar { a: BBB, b: AAA }));
    assert_eq!(declared(&setup(on, 1, 0)), Some(SimCommand::DeclareWar { a: BBB, b: CCC }));
    assert_eq!(declared(&setup(on, 1, 1)), Some(SimCommand::DeclareWar { a: BBB, b: AAA }));
    // 200 < 必要兵力(200) 223.6 × 1.35 なので宣戦しない。同じ兵力では倍率 1 でも宣戦しない
    // (防御側の補正の分だけ必要兵力が大きい)。倍率を 0.85 まで下げれば宣戦する (223.6 × 0.85 <= 200)。
    assert_eq!(declared(&setup(on, 2, 2)), None);
    let even = r#""ai_declare_war": true, "ai_war_strength_ratio": 1"#;
    assert_eq!(declared(&setup(even, 2, 2)), None);
    let low = r#""ai_declare_war": true, "ai_war_strength_ratio": "0.85""#;
    assert_eq!(declared(&setup(low, 2, 2)), Some(SimCommand::DeclareWar { a: BBB, b: AAA }));
    // 戦線 (敵と接する土地) があれば新たに宣戦しない (総力戦: 講和もしない)。
    let mut at_war = setup(on, 0, 0);
    war(&mut at_war, BBB, CCC);
    assert_eq!(declared(&at_war), None);
    // 隣接していない DDD には宣戦しない。DDD と戦争中でも戦線が無いので、隣の AAA に宣戦する。
    let mut far_war = setup(on, 0, 0);
    war(&mut far_war, BBB, DDD);
    assert_eq!(declared(&far_war), Some(SimCommand::DeclareWar { a: BBB, b: AAA }));

    // 宣戦した日の部隊運用は、宣戦した相手を敵として判断する (コマンドは宣戦が先)。
    let w = setup(on, 0, 1);
    let cmds = decide_daily(&w, BBB);
    assert_eq!(cmds[0], SimCommand::DeclareWar { a: BBB, b: AAA });
    assert!(cmds.iter().any(|c| matches!(c, SimCommand::MoveUnit { to, .. } if *to == p(3))), "{cmds:?}");
    let mut w = w;
    set_ai(&mut w, BBB, true);
    let events = steps(&mut w, DAY);
    assert!(failures(&events).is_empty(), "{events:?}");
    assert!(w.at_war(BBB, AAA));
}

/// AAA と BBB が戦争中で、BBB の陸地 (P4..P6) をすべて AAA が占領した帯状マップ (BBB は滅んだ陣営)。
fn strip_with_destroyed_bbb(rules: &str) -> World {
    let mut w = strip_with(rules, None);
    war(&mut w, AAA, BBB);
    for prov in 4..=6 {
        apply(&mut w, SimCommand::SetController { province: p(prov), realm: AAA });
    }
    w
}

#[test]
fn destroyed_enemies_are_inactive_so_the_ai_declares_on_the_next_neighbor() {
    // 陸地もユニットも無い BBB との戦争は残っているが、AAA は「戦争中」で止まらず隣の CCC (P7) に宣戦する。
    let mut w = strip_with_destroyed_bbb(r#""ai_declare_war": true"#);
    let a = spawn(&mut w, AAA, 1);
    let cmds = decide_daily(&w, AAA);
    assert_eq!(cmds[0], SimCommand::DeclareWar { a: AAA, b: CCC }, "{cmds:?}");
    // 宣戦した CCC の空き地 (P7) を取りに行く。
    assert!(cmds.contains(&SimCommand::MoveUnit { unit: a, to: p(7) }), "{cmds:?}");
    set_ai(&mut w, AAA, true);
    let events = steps(&mut w, DAY);
    assert!(failures(&events).is_empty(), "{events:?}");
    assert!(w.at_war(AAA, CCC));

    // BBB のユニットが残っていても (陸地は無い)、戦線が無いので同じく次の隣国に宣戦する。
    let mut w = strip_with_destroyed_bbb(r#""ai_declare_war": true"#);
    spawn(&mut w, AAA, 1);
    spawn(&mut w, AAA, 1);
    let bbb = spawn(&mut w, BBB, 8); // 帯の端 (DDD 領) に取り残された BBB の部隊
    assert!(w.unit(bbb).is_some());
    let cmds = decide_daily(&w, AAA);
    assert_eq!(cmds[0], SimCommand::DeclareWar { a: AAA, b: CCC }, "{cmds:?}");
}

#[test]
fn without_war_declarations_the_ai_rallies_to_foreign_borders_after_its_enemy_is_destroyed() {
    let mut w = strip_with_destroyed_bbb("");
    let a = spawn(&mut w, AAA, 1);
    // 敵と接する土地が無いので、平時と同じく他陣営 (CCC) との国境 P6 に集結する。
    assert_eq!(decide_daily(&w, AAA), vec![SimCommand::MoveUnit { unit: a, to: p(6) }]);

    // 編成も前線 (P6) の近くで行う。P4..P6 は占領地なので既定では編成できず、P3 が最も近い。
    let rules = r#""initial_stockpile": 100, "recruit_cost": 10"#;
    let w = strip_with_destroyed_bbb(rules);
    assert_eq!(
        decide_daily(&w, AAA),
        vec![SimCommand::RecruitUnit { owner: AAA, province: p(3), unit_type: None }]
    );
    // `recruit_in_occupied` なら占領地の P6 で編成する。
    let w = strip_with_destroyed_bbb(&format!(r#"{rules}, "recruit_in_occupied": true"#));
    assert_eq!(
        decide_daily(&w, AAA),
        vec![SimCommand::RecruitUnit { owner: AAA, province: p(6), unit_type: None }]
    );
}

#[test]
fn ai_stops_recruiting_once_its_army_meets_the_goal() {
    let recruits = |w: &World| {
        decide_daily(w, AAA)
            .iter()
            .filter(|c| matches!(c, SimCommand::RecruitUnit { .. }))
            .count()
    };
    let rules = r#""initial_stockpile": 1000, "recruit_cost": 10"#;
    // 平時 (宣戦しない): 目標 = 前線 (P3 の 1 つ) × 兵力上限 100。
    let mut w = strip_with(rules, None);
    assert_eq!(recruits(&w), 1);
    spawn(&mut w, AAA, 1);
    assert_eq!(recruits(&w), 0, "100 >= 100");
    // 宣戦できるなら最も弱い隣国の必要兵力 × 1.35 まで (ただし前線 × 兵力上限 × 3 で頭打ち)。
    let mut w = strip_with(&format!(r#"{rules}, "ai_declare_war": true"#), None);
    spawn(&mut w, AAA, 1);
    spawn(&mut w, BBB, 5);
    assert_eq!(recruits(&w), 1, "100 < 111.8 × 1.35");
    for _ in 0..3 {
        spawn(&mut w, BBB, 5);
    }
    spawn(&mut w, AAA, 1);
    spawn(&mut w, AAA, 1);
    assert_eq!(recruits(&w), 0, "300 >= min(300, 447.2 × 1.35)");
    // 戦時: 目標 = max(前線 × 兵力上限, 必要兵力(敵の総兵力 400) 447.2 × ai_attack_ratio 1.1) = 491.9。
    let mut w = strip_with(rules, None);
    war(&mut w, AAA, BBB);
    for _ in 0..4 {
        spawn(&mut w, BBB, 6);
    }
    for _ in 0..4 {
        spawn(&mut w, AAA, 1);
    }
    assert_eq!(recruits(&w), 1, "400 < 491.9");
    spawn(&mut w, AAA, 1);
    assert_eq!(recruits(&w), 0, "500 >= 491.9");
    // 他陣営と接していない (前線が無い) 陣営は編成しない。
    let mut w = strip_with(rules, None);
    for prov in 4..=8 {
        apply(&mut w, SimCommand::SetController { province: p(prov), realm: AAA });
    }
    assert_eq!(recruits(&w), 0);

    // 狭い 1 県正面でも自領土が 6 県あれば、前線×3 (300) を超えて自領土数×兵力上限 (600) まで編成する。
    let mut w = strip_with(&format!(r#"{rules}, "ai_declare_war": true"#), None);
    apply(&mut w, SimCommand::SetOwner { state: StateId(2), realm: AAA });
    for _ in 0..3 {
        spawn(&mut w, AAA, 1);
    }
    for _ in 0..3 {
        spawn(&mut w, CCC, 7);
    }
    // AAA: 領土 6, 前線 1 (P6), 現兵力 300, 相手 CCC: 300 × 1.5 = 450 -> 編成を続ける。
    assert_eq!(recruits(&w), 1);
    for _ in 0..3 {
        spawn(&mut w, AAA, 1);
    }
    // 相手がさらに強くても (800 × 1.5 = 1200)、領土数上限 600 で頭打ち。
    for _ in 0..5 {
        spawn(&mut w, CCC, 7);
    }
    assert_eq!(recruits(&w), 0, "600 >= min(max(300, 600), 1200)");
}

#[test]
fn ai_attacks_a_winnable_neighbor_instead_of_guarding_against_it() {
    // AAA の 2 部隊が P3 に、BBB の 1 部隊が P4 に。100 × 1.2 <= 200 なので、P4 の敵は P3 への脅威として
    // 守るより攻めて抑える (防御に兵力を取られて攻め切れない膠着を防ぐ)。
    let mut w = strip_with("", None);
    let a1 = spawn(&mut w, AAA, 3);
    let a2 = spawn(&mut w, AAA, 3);
    spawn(&mut w, BBB, 4);
    war(&mut w, AAA, BBB);
    assert_eq!(
        decide_daily(&w, AAA),
        vec![
            SimCommand::MoveUnit { unit: a1, to: p(4) },
            SimCommand::MoveUnit { unit: a2, to: p(4) },
        ]
    );
}

#[test]
fn ai_waits_next_to_the_target_until_the_attack_is_strong_enough_and_rests_weak_units() {
    // AAA: P1 に 100 の部隊、P2 に兵力 40 の消耗した部隊。BBB: P4 に 100。
    // 総兵力 140 >= 120 なので勝算はあるが、動ける兵力 100 < 120 なので突入せず、隣接する P3 で待つ。
    let mut w = strip_with("", None);
    let a = spawn(&mut w, AAA, 1);
    let weak = spawn(&mut w, AAA, 2);
    spawn(&mut w, BBB, 4);
    war(&mut w, AAA, BBB);
    let i = w.units.iter().position(|u| u.id == weak).unwrap();
    w.units[i].strength = Fixed::from_int(40);
    assert_eq!(decide_daily(&w, AAA), vec![SimCommand::MoveUnit { unit: a, to: p(3) }]);
    // 既に隣接地 (P3) にいればその場で待つ (コマンドなし)。
    let j = w.units.iter().position(|u| u.id == a).unwrap();
    w.units[j].location = p(3);
    assert!(decide_daily(&w, AAA).is_empty());
    // 回復して兵力が上限の半分以上になれば動ける兵力に入り、揃ったので攻撃する。
    w.units[i].strength = Fixed::from_int(50);
    assert_eq!(
        decide_daily(&w, AAA),
        vec![
            SimCommand::MoveUnit { unit: a, to: p(4) },
            SimCommand::MoveUnit { unit: weak, to: p(4) },
        ]
    );
}

#[test]
fn ai_stops_after_the_match_is_decided() {
    let rules = r#""victory_land_ratio": "0.3""#; // BBB は陸 3/8 = 0.375 で初日に勝つ
    let mut w = strip_with(rules, None);
    let b = spawn(&mut w, BBB, 6);
    set_ai(&mut w, AAA, true);
    set_ai(&mut w, BBB, true);
    let events = steps(&mut w, DAY);
    assert!(w.match_outcome().is_some());
    assert!(w.unit(b).unwrap().movement.is_none(), "決着した日から AI は動かない: {events:?}");
    assert!(!events.iter().any(|e| matches!(e, WorldEvent::UnitMoveOrdered { .. })));
}

// ---- 日次処理への組み込み ----

#[test]
fn ai_phase_matches_applying_decide_daily_in_realm_id_order() {
    // 日の途中で使い回す集計 (AiDay) が、各 Realm ごとに decide_daily を呼んだ結果と一致すること。
    let mut base = japan_with_rules(MATCH_RULES, 3);
    all_ai(&mut base);
    for day in 0..40u64 {
        let mut ai = base.clone();
        let mut manual = base.clone();
        // 日付境界の直前まで進める (この間は日次処理がない)。
        let to_boundary = ai.clock().ticks_to_next_day();
        for _ in 1..to_boundary {
            ai.step();
            manual.step();
        }
        let ai_events = ai.step();
        assert!(failures(&ai_events).is_empty(), "day {day}: {:?}", failures(&ai_events));

        // AI を外して日次処理 (収入・補充・勝敗) だけ進め、decide_daily を Realm ID 順に適用する。
        let ai_realms = std::mem::take(&mut manual.ai_realms);
        manual.step();
        manual.ai_realms = ai_realms;
        if manual.match_outcome().is_none() {
            manual.prune_ai_orders();
            let tops: Vec<RealmId> = manual
                .ai_realms()
                .iter()
                .copied()
                .filter(|&r| manual.realm(r).unwrap().parent.is_none())
                .collect();
            let mut events = Vec::new();
            for realm in tops {
                for cmd in decide_daily(&manual, realm) {
                    manual.apply_ai_command(realm, cmd, &mut events);
                }
            }
            assert!(failures(&events).is_empty());
        }
        assert_eq!(manual.state_hash(), ai.state_hash(), "day {day}");
        base = ai;
    }
}

#[test]
fn step_n_with_ai_matches_repeated_step() {
    let mut base = japan_with_rules(MATCH_RULES, 11);
    all_ai(&mut base);
    let mut bulk = base.clone();
    let mut single = base.clone();
    let n = 10 * DAY as u32 + 7;
    let bulk_events = bulk.step_n(n).unwrap();
    let mut single_events = Vec::new();
    for _ in 0..n {
        single_events.extend(single.step());
    }
    let strip = |v: Vec<WorldEvent>| -> Vec<WorldEvent> {
        v.into_iter().filter(|e| !matches!(e, WorldEvent::TickAdvanced { .. })).collect()
    };
    assert_eq!(bulk.state_hash(), single.state_hash());
    assert_eq!(strip(bulk_events), strip(single_events));
}

#[test]
fn ai_events_are_returned_by_step() {
    let mut w = strip_with("", None);
    let a = spawn(&mut w, AAA, 1);
    set_ai(&mut w, AAA, true);
    let events = steps(&mut w, DAY);
    assert!(events.contains(&WorldEvent::UnitMoveOrdered { unit: a, to: p(3), steps: 2 }), "{events:?}");
}

// ---- 決定論・リプレイ・セーブ ----

/// 3 陣営すべて AI の日本地図の対局を 1 年または決着まで進め、日ごとの state_hash とイベントの集計を返す。
fn run_match(seed: u64) -> (Vec<u64>, Vec<WorldEvent>, World) {
    let mut w = japan_with_rules(MATCH_RULES, seed);
    all_ai(&mut w);
    let mut hashes = Vec::new();
    let mut events = Vec::new();
    for _ in 0..365 {
        events.extend(w.step_n(DAY as u32).unwrap());
        hashes.push(w.state_hash());
        if w.match_outcome().is_some() {
            break;
        }
    }
    (hashes, events, w)
}

#[test]
fn all_ai_match_on_japan_is_deterministic_and_has_no_failed_commands() {
    let (h1, e1, w1) = run_match(5);
    let (h2, e2, w2) = run_match(5);
    assert_eq!(h1, h2, "日ごとの state_hash が一致");
    assert_eq!(e1, e2);
    assert!(failures(&e1).is_empty(), "{:?}", failures(&e1));
    assert!(count(&e1, |e| matches!(e, WorldEvent::WarDeclared { .. })) > 0);
    assert!(count(&e1, |e| matches!(e, WorldEvent::BattleStarted { .. })) > 0);
    assert!(count(&e1, |e| matches!(e, WorldEvent::UnitRecruited { .. })) > 0);
    assert!(w1.match_outcome().is_some(), "1 年以内に決着する");
    assert_eq!(w1.match_outcome(), w2.match_outcome());
}

/// 回帰: WJP が陸地とユニットをすべて失った後も、WJP との戦争の記録のせいで EJP が「戦争中」の
/// まま止まり、前線が消えて後方に編成が積み上がっていた (1 年で UnitRecruited 276)。
#[test]
fn ai_keeps_fighting_after_a_side_is_destroyed_and_does_not_recruit_endlessly() {
    let rules = r#""initial_stockpile": 100, "max_stockpile": 1000,
        "base_daily_income": 2, "province_daily_income": 1, "reinforce_cost_per_strength": "0.2",
        "recruit_cost": 60, "recruit_initial_strength": 60, "ai_declare_war": true"#;
    let mut w = japan_with_rules(rules, 7);
    all_ai(&mut w);
    let events = w.step_n(365 * DAY as u32).unwrap();
    assert!(failures(&events).is_empty(), "{:?}", failures(&events));
    let recruited = count(&events, |e| matches!(e, WorldEvent::UnitRecruited { .. }));
    assert!(recruited < 60, "編成が際限なく積み上がらない: {recruited}");
    // 陸地を持つ陣営どうしはすべて戦争中 (総力戦が止まらない)。1 陣営だけなら全土を支配している。
    let alive: Vec<RealmId> = [RealmId(1), RealmId(2), RealmId(3)]
        .into_iter()
        .filter(|&r| w.side_land_ratio(r) > Fixed::ZERO)
        .collect();
    for (i, &a) in alive.iter().enumerate() {
        for &b in &alive[i + 1..] {
            assert!(w.at_war(a, b), "{a:?} と {b:?} が戦争していない");
        }
    }
    if let [only] = alive.as_slice() {
        assert_eq!(w.side_land_ratio(*only), Fixed::ONE);
    }
}

#[test]
fn replay_of_set_realm_ai_only_reproduces_the_ai_match() {
    let mut w = japan_with_rules(MATCH_RULES, 0);
    let mut rec = ReplayRecorder::start(&mut w, 9);
    for r in [RealmId(1), RealmId(2), RealmId(3)] {
        rec.apply(&mut w, SimCommand::SetRealmAi { realm: r, enabled: true }).unwrap();
    }
    for _ in 0..(40 * DAY) {
        w.step();
    }
    // 途中で 1 陣営を AI から外し、また戻す (外部コマンドとして記録される)。
    rec.apply(&mut w, SimCommand::SetRealmAi { realm: RealmId(2), enabled: false }).unwrap();
    for _ in 0..(3 * DAY) {
        w.step();
    }
    rec.apply(&mut w, SimCommand::SetRealmAi { realm: RealmId(2), enabled: true }).unwrap();
    for _ in 0..(20 * DAY) {
        w.step();
    }
    let log = rec.finish(&w);
    assert_eq!(log.commands.len(), 5, "AI のコマンドは記録しない");
    let json = log.to_json_pretty();
    let parsed = ReplayLog::from_json(&json).unwrap();
    let mut fresh = japan_with_rules(MATCH_RULES, 0);
    let outcome = ReplayLog::run(&mut fresh, &parsed).unwrap();
    assert_eq!(outcome.end_state_hash, w.state_hash());
}

#[test]
fn save_load_in_the_middle_of_an_ai_war_continues_identically() {
    let base = japan_with_rules(MATCH_RULES, 2);
    // AI どうしの戦争が始まって部隊が動いている日 (宣戦は初日) を探してセーブ位置にする。
    let mut probe = base.clone();
    all_ai(&mut probe);
    let mut t = 0;
    for tick in 1..=(30 * DAY) {
        probe.step();
        if !probe.wars().is_empty()
            && !probe.ai_orders().is_empty()
            && probe.units().iter().any(|u| u.movement.as_ref().is_some_and(|m| m.progress > Fixed::ZERO))
        {
            t = tick;
            break;
        }
    }
    assert!(t > 0, "AI の戦争中の状態が見つからない");
    let events = assert_save_load_trajectory_eq(&base, all_ai, t, 3 * DAY);
    assert!(failures(&events).is_empty());
    assert!(
        events.iter().any(|e| matches!(e, WorldEvent::UnitMoveOrdered { .. })),
        "継続区間で AI が判断している"
    );
}

#[test]
fn save_round_trips_ai_state_and_rejects_invalid_ai_entries() {
    let mut w = japan_with_rules(MATCH_RULES, 4);
    all_ai(&mut w);
    steps(&mut w, 2 * DAY + 5);
    assert!(!w.ai_orders().is_empty());
    let save = w.to_save();
    assert_eq!(save.ai_realms, vec![RealmId(1), RealmId(2), RealmId(3)]);
    let mut loaded = japan_with_rules(MATCH_RULES, 4);
    loaded.apply_save(&WorldSave::from_json(&save.to_json_pretty()).unwrap()).unwrap();
    assert_eq!(loaded.ai_realms(), w.ai_realms());
    assert_eq!(loaded.ai_orders(), w.ai_orders());

    let before = loaded.state_hash();
    let tamper = |f: &dyn Fn(&mut WorldSave)| {
        let mut s = save.clone();
        f(&mut s);
        s
    };
    for bad in [
        tamper(&|s| s.ai_realms = vec![RealmId(0)]),
        tamper(&|s| s.ai_realms = vec![RealmId(2), RealmId(1)]),
        tamper(&|s| s.ai_realms = vec![RealmId(99)]),
        tamper(&|s| s.ai_orders[0].target = p(0)),
        tamper(&|s| s.ai_orders[0].unit = UnitId(9999)),
    ] {
        assert!(matches!(loaded.apply_save(&bad), Err(SaveError::Invalid { .. })), "{bad:?}");
    }
    // 形が正しい改変は state_hash の不一致で拒否される。
    let flipped = tamper(&|s| s.ai_orders[0].attack = !s.ai_orders[0].attack);
    assert!(matches!(loaded.apply_save(&flipped), Err(SaveError::StateHashMismatch { .. })));
    let fewer = tamper(&|s| s.ai_realms = vec![RealmId(1)]);
    assert!(matches!(loaded.apply_save(&fewer), Err(SaveError::StateHashMismatch { .. })));
    assert_eq!(loaded.state_hash(), before, "失敗したロードは World を変えない");
}

#[test]
fn existing_assets_have_no_ai_and_behave_as_before() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut w = World::load_from_dir(dir).unwrap();
    assert!(w.ai_realms().is_empty());
    let events = w.step_n(3 * DAY as u32).unwrap();
    assert!(events.iter().all(|e| !matches!(
        e,
        WorldEvent::UnitMoveOrdered { .. } | WorldEvent::RealmAiChanged { .. } | WorldEvent::AiCommandFailed { .. }
    )));
    assert!(w.ai_orders().is_empty());
}

// ---- M4b-1: AI プロファイル ----

/// 帯状マップに `ai_profiles` と `realms.json` の `ai_profile` を足したもの (`assign` は (タグ, 名前))。
fn strip_with_profiles(rules: &str, profiles: &str, assign: &[(&str, &str)]) -> Result<World, LoadError> {
    let scenario = format!(
        r#"{{ "rules": {{ "unit_speed": 500 {}{} }}, "ai_profiles": {{ {profiles} }} }}"#,
        if rules.is_empty() { "" } else { "," },
        rules
    );
    let dir = write_strip(Some(&scenario), None);
    let realm = |tag: &str, name: &str, color: &str| {
        let profile = assign
            .iter()
            .find(|(t, _)| *t == tag)
            .map(|(_, p)| format!(r#","ai_profile":"{p}""#))
            .unwrap_or_default();
        format!(r#"{{"tag":"{tag}","name":"{name}","color":{color}{profile}}}"#)
    };
    let realms = format!(
        "[{},{},{},{}]",
        realm("AAA", "Alpha", "[200,0,0]"),
        realm("BBB", "Beta", "[0,200,0]"),
        realm("CCC", "Gamma", "[0,0,200]"),
        realm("DDD", "Delta", "[200,200,0]")
    );
    std::fs::write(dir.join("data/realms.json"), realms).unwrap();
    World::load_from_dir(dir)
}

#[test]
fn ai_profiles_resolve_over_rules_and_are_validated() {
    use crate::ai_profile::{AiPriorities, AiProfile};
    let rules = r#""ai_declare_war": true, "ai_attack_ratio": "1.5""#;
    let profiles = r#""calm": { "declare_war": false, "reserve_stockpile": 20,
        "priorities": { "garrison": 2 } }, "unused": {}"#;
    let w = strip_with_profiles(rules, profiles, &[("BBB", "calm")]).unwrap();
    // 割り当ての無い Realm は rules.ai_* と既定値だけ。
    let plain = w.ai_profile(AAA);
    assert_eq!(plain, AiProfile::from_rules(&w.scenario().rules));
    assert!(plain.declare_war && plain.name.is_none());
    assert_eq!(plain.attack_margin, Fixed::from_milli(1500));
    // 割り当てた Realm は指定した項目だけ上書きし、残りは rules を引き継ぐ。
    let calm = w.ai_profile(BBB);
    assert_eq!(calm.name.as_deref(), Some("calm"));
    assert!(!calm.declare_war && calm.recruit);
    assert_eq!(calm.attack_margin, Fixed::from_milli(1500));
    assert_eq!(calm.reserve_stockpile, Fixed::from_int(20));
    assert_eq!(calm.priorities, AiPriorities { garrison: 2, ..AiPriorities::default() });
    assert_eq!((calm.max_strength_per_front, calm.assign_rounds), (3, 4));
    assert_eq!(w.ai_profile_name(BBB), Some("calm"));
    assert_eq!(w.ai_profile_name(CCC), None);

    // 誤り: 定義の無い名前、範囲外の値、名前の形式、未知の項目。
    assert!(matches!(
        strip_with_profiles("", "", &[("CCC", "missing")]),
        Err(LoadError::UnknownAiProfile { tag, profile }) if tag == "CCC" && profile == "missing"
    ));
    for (body, needle) in [
        (r#""x": { "war_margin": 0 }"#, "war_margin"),
        (r#""x": { "attack_margin": "-1" }"#, "attack_margin"),
        (r#""x": { "reserve_stockpile": -5 }"#, "reserve_stockpile"),
        (r#""x": { "max_strength_per_front": 0 }"#, "max_strength_per_front"),
        (r#""x": { "assign_rounds": 17 }"#, "assign_rounds"),
        (r#""x": { "priorities": { "attack": 17 } }"#, "priorities.attack"),
        (r#""Bad": {}"#, "name"),
        (r#""9lives": {}"#, "name"),
    ] {
        let err = strip_with_profiles("", body, &[]).unwrap_err();
        assert!(
            matches!(&err, LoadError::InvalidAiProfile { reason, .. } if reason.contains(needle)),
            "{body}: {err}"
        );
    }
    assert!(strip_with_profiles("", r#""x": { "agression": 1 }"#, &[]).is_err());
    assert!(strip_with_profiles("", r#""x": { "priorities": { "atack": 1 } }"#, &[]).is_err());
}

#[test]
fn ai_profiles_are_part_of_data_hash_only_when_present() {
    let base = strip_with("", None);
    let empty = strip_with_profiles("", "", &[]).unwrap();
    assert_eq!(base.data_hash(), empty.data_hash(), "空の ai_profiles はハッシュを変えない");
    let defined = strip_with_profiles("", r#""calm": { "declare_war": false }"#, &[]).unwrap();
    assert_ne!(defined.data_hash(), base.data_hash());
    let assigned = strip_with_profiles("", r#""calm": { "declare_war": false }"#, &[("BBB", "calm")]).unwrap();
    assert_ne!(assigned.data_hash(), defined.data_hash());
    let other_value = strip_with_profiles("", r#""calm": { "declare_war": true }"#, &[("BBB", "calm")]).unwrap();
    assert_ne!(other_value.data_hash(), assigned.data_hash());
    let other_realm = strip_with_profiles("", r#""calm": { "declare_war": false }"#, &[("AAA", "calm")]).unwrap();
    assert_ne!(other_realm.data_hash(), assigned.data_hash());
    // 動的状態ではないので state_hash は変わらない。
    assert_eq!(assigned.state_hash(), base.state_hash());
}

#[test]
fn ai_profiles_change_war_and_recruit_decisions_per_realm() {
    let declared = |w: &World, realm: RealmId| {
        decide_daily(w, realm)
            .into_iter()
            .find(|c| matches!(c, SimCommand::DeclareWar { .. }))
    };
    // BBB 200 と AAA 200・CCC 200 は既定の倍率 1.35 では宣戦しない (既存のテストと同じ配置)。
    let setup = |profiles: &str, assign: &[(&str, &str)]| {
        let mut w = strip_with_profiles(r#""ai_declare_war": true"#, profiles, assign).unwrap();
        for _ in 0..2 {
            spawn(&mut w, BBB, 5);
            spawn(&mut w, AAA, 1);
            spawn(&mut w, CCC, 7);
        }
        w
    };
    let bold = r#""bold": { "war_margin": "0.85" }, "calm": { "declare_war": false, "war_margin": "0.5" }"#;
    assert_eq!(declared(&setup(bold, &[]), BBB), None);
    assert_eq!(
        declared(&setup(bold, &[("BBB", "bold")]), BBB),
        Some(SimCommand::DeclareWar { a: BBB, b: AAA })
    );
    // 宣戦しないプロファイルは倍率がいくら低くても宣戦しない。AAA のプロファイルは BBB の判断に効かない。
    assert_eq!(declared(&setup(bold, &[("BBB", "calm")]), BBB), None);
    assert_eq!(declared(&setup(bold, &[("AAA", "bold")]), BBB), None);

    // 編成: 予備 70 なら 100 < 40 + 70 で編成しない。recruit: false も編成しない。
    let rules = r#""initial_stockpile": 100, "recruit_cost": 40"#;
    let recruit = |profiles: &str, assign: &[(&str, &str)]| {
        let w = strip_with_profiles(rules, profiles, assign).unwrap();
        decide_daily(&w, AAA)
            .into_iter()
            .any(|c| matches!(c, SimCommand::RecruitUnit { .. }))
    };
    let p = r#""saver": { "reserve_stockpile": 70 }, "idle": { "recruit": false }"#;
    assert!(recruit(p, &[]));
    assert!(!recruit(p, &[("AAA", "saver")]));
    assert!(!recruit(p, &[("AAA", "idle")]));
}

#[test]
fn ai_trace_explains_decisions_without_changing_the_simulation() {
    let mut plain = japan_with_rules(MATCH_RULES, 3);
    all_ai(&mut plain);
    let mut traced = plain.clone();
    traced.set_ai_trace(true);
    for _ in 0..(10 * DAY) {
        plain.step();
        traced.step();
    }
    assert_eq!(plain.state_hash(), traced.state_hash(), "記録の有無で結果は変わらない");
    assert!(plain.take_ai_trace().is_empty(), "記録していなければ空");
    let trace = traced.take_ai_trace();
    assert!(traced.take_ai_trace().is_empty(), "取り出した分は消える");
    // 1 日に AI 担当の最上位 Realm の数だけ (日本地図は 3 陣営)。
    assert!(trace.len() >= 10 * 2, "{}", trace.len());
    let first_day: Vec<&str> = trace.iter().filter(|e| e.day == 1).map(|e| e.realm.as_str()).collect();
    assert_eq!(first_day, ["EJP", "WJP", "KYU"]);
    // 宣戦した記録は、候補の比較 (必要兵力 × 倍率 <= 自陣営の総兵力) で説明できる。
    let war = trace
        .iter()
        .find_map(|e| e.war.as_ref().filter(|w| w.declared.is_some()).map(|w| (e, w)))
        .expect("10 日の間にどこかが宣戦している");
    let (entry, w) = war;
    let target = w.declared.as_deref().unwrap();
    let c = w.candidates.iter().find(|c| c.target == target).unwrap();
    assert!(c.ok && entry.strength >= c.needed && c.needed == c.required * w.margin);
    assert!(entry.enemies.iter().any(|e| e == target));
    // 編成の理由はいずれかの決まった語。
    for e in &trace {
        assert!(
            [
                "recruited",
                "goal_reached",
                "stockpile_below_threshold",
                "no_eligible_site",
                "profile_no_recruit",
                "resources_disabled",
            ]
            .contains(&e.recruit.reason),
            "{e:?}"
        );
    }
    let json = serde_json::to_string(&trace[0]).unwrap();
    assert!(json.contains(r#""recruit":{"#) && json.contains(r#""units":{"#), "{json}");
}

/// 日本地図にプロファイルを足したもの (`realms.json` は書き換えた写し)。
fn japan_with_profiles(rules: &str, profiles: &str, assign: &[(&str, &str)], seed: u64) -> World {
    let dir = crate::test_support::TempDir::new("gsg_ai_profile_test");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::create_dir_all(dir.join("map")).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    for f in ["states.json", "provinces.json", "adjacencies.json", "units.json"] {
        std::fs::copy(src.join("data").join(f), dir.join("data").join(f)).unwrap();
    }
    std::fs::copy(src.join("map/japan_provinces.png"), dir.join("map/japan_provinces.png")).unwrap();
    let realms = std::fs::read_to_string(src.join("data/realms.json")).unwrap();
    let mut realms: serde_json::Value = serde_json::from_str(&realms).unwrap();
    for r in realms.as_array_mut().unwrap() {
        let tag = r["tag"].as_str().unwrap().to_string();
        if let Some((_, p)) = assign.iter().find(|(t, _)| *t == tag) {
            r["ai_profile"] = serde_json::Value::String((*p).to_string());
        }
    }
    std::fs::write(dir.join("data/realms.json"), realms.to_string()).unwrap();
    std::fs::write(
        dir.join("data/scenario.json"),
        format!(r#"{{ "seed": {seed}, "rules": {{ {rules} }}, "ai_profiles": {{ {profiles} }} }}"#),
    )
    .unwrap();
    World::load_from_dir(dir).unwrap()
}

#[test]
fn ai_profiles_keep_save_load_and_replay_deterministic() {
    let profiles = r#""bold": { "war_margin": "0.9", "attack_margin": "1.0",
        "priorities": { "attack": 1, "garrison": 6 }, "assign_rounds": 6 },
        "turtle": { "declare_war": false, "reserve_stockpile": 40, "max_strength_per_front": 5 }"#;
    let base = japan_with_profiles(MATCH_RULES, profiles, &[("KYU", "bold"), ("EJP", "turtle")], 5);
    let plain = japan_with_rules(MATCH_RULES, 5);
    assert_ne!(base.data_hash(), plain.data_hash());

    // プロファイルで結果が変わる (同じシードの割り当て無しと比べる)。
    let run = |w: &World| {
        let mut w = w.clone();
        all_ai(&mut w);
        steps(&mut w, 40 * DAY);
        w.state_hash()
    };
    assert_ne!(run(&base), run(&plain), "プロファイルが判断に効いている");
    assert_eq!(run(&base), run(&base), "同じ入力なら同じ結果");

    // 途中セーブからの継続が一致する。
    let events = assert_save_load_trajectory_eq(&base, all_ai, 12 * DAY + 7, 5 * DAY);
    assert!(failures(&events).is_empty());

    // リプレイで最後のハッシュが一致する。
    let mut w = base.clone();
    let mut rec = ReplayRecorder::start(&mut w, 5);
    for realm in [RealmId(1), RealmId(2), RealmId(3)] {
        rec.apply(&mut w, SimCommand::SetRealmAi { realm, enabled: true }).unwrap();
    }
    for _ in 0..(20 * DAY) {
        w.step();
    }
    let log = rec.finish(&w);
    let parsed = ReplayLog::from_json(&log.to_json_pretty()).unwrap();
    let mut fresh = base.clone();
    let outcome = ReplayLog::run(&mut fresh, &parsed).unwrap();
    assert_eq!(outcome.end_state_hash, w.state_hash());
}

#[test]
fn default_profile_is_the_base_for_every_realm() {
    let profiles = r#""default": { "declare_war": false, "attack_margin": "1.3", "assign_rounds": 2 },
        "bold": { "declare_war": true }"#;
    let w = strip_with_profiles(r#""ai_declare_war": true"#, profiles, &[("BBB", "bold")]).unwrap();
    // 割り当ての無い AAA も default を使う。
    let a = w.ai_profile(AAA);
    assert!(!a.declare_war && a.name.is_none());
    assert_eq!((a.attack_margin, a.assign_rounds), (Fixed::from_milli(1300), 2));
    // bold は default の上に重なる (書いていない項目は default のまま)。
    let b = w.ai_profile(BBB);
    assert!(b.declare_war);
    assert_eq!((b.attack_margin, b.assign_rounds), (Fixed::from_milli(1300), 2));
    assert_eq!(b.name.as_deref(), Some("bold"));
}

// ---- M5a Step 3: 州タグの重み ----

/// 帯状マップの P6・P7 にタグ `hq` を付け、`ai_profiles` を足したもの。
fn strip_tagged(profiles: &str) -> Result<World, LoadError> {
    let scenario = format!(r#"{{ "rules": {{ "unit_speed": 500 }}, "ai_profiles": {{ {profiles} }} }}"#);
    let dir = write_strip(Some(&scenario), None);
    let provinces = r#"{"sea_rgb":[0,0,255],"provinces":[
        {"id":1,"name":"P1","rgb":[1,1,1],"state_id":1},
        {"id":2,"name":"P2","rgb":[2,2,2],"state_id":1},
        {"id":3,"name":"P3","rgb":[3,3,3],"state_id":1},
        {"id":4,"name":"P4","rgb":[4,4,4],"state_id":2},
        {"id":5,"name":"P5","rgb":[5,5,5],"state_id":2},
        {"id":6,"name":"P6","rgb":[6,6,6],"state_id":2,"tags":["hq"]},
        {"id":7,"name":"P7","rgb":[7,7,7],"state_id":3,"tags":["hq"]},
        {"id":8,"name":"P8","rgb":[8,8,8],"state_id":4},
        {"id":9,"name":"Sea","rgb":[9,9,9],"kind":"sea"},
        {"id":10,"name":"Alps","rgb":[10,10,10],"kind":"impassable","state_id":2}]}"#;
    std::fs::write(dir.join("data/provinces.json"), provinces).unwrap();
    World::load_from_dir(dir)
}

#[test]
fn tag_weights_raise_the_priority_of_attacking_tagged_provinces() {
    // BBB (P4..P6) の部隊は P5。AAA の P3 と CCC の P7 はどちらも空き地で、距離も段階も同じなら ID の小さい P3。
    let setup = |profiles: &str| {
        let mut w = strip_tagged(profiles).unwrap();
        let u = spawn(&mut w, BBB, 5);
        war(&mut w, BBB, AAA);
        war(&mut w, BBB, CCC);
        (w, u)
    };
    let (w, u) = setup("");
    assert_eq!(decide_daily(&w, BBB), vec![SimCommand::MoveUnit { unit: u, to: p(3) }]);
    // `hq` の州を取る目標の段階を 1 上げると、CCC の P7 (hq) を先に取りに行く。
    let (w, u) = setup(r#""default": { "province_tags": { "hq": { "attack": 1 } } }"#);
    assert_eq!(w.ai_profile(BBB).tag_weights["hq"].attack, 1);
    assert_eq!(decide_daily(&w, BBB), vec![SimCommand::MoveUnit { unit: u, to: p(7) }]);
    // `defend` は自陣営の P6 (hq) の駐屯を上げる (段階 4 → 1。P3 の占領 (段階 1・距離 2) より近い)。
    let (w, u) = setup(r#""default": { "province_tags": { "hq": { "defend": 3 } } }"#);
    assert_eq!(decide_daily(&w, BBB), vec![SimCommand::MoveUnit { unit: u, to: p(6) }]);
}

#[test]
fn tag_weights_raise_the_priority_and_garrison_of_defending_tagged_provinces() {
    // BBB の部隊は P5。AAA の大軍が P3、CCC の大軍が P7 にいて、P4 と P6 がどちらも脅かされている
    // (勝算が無いので攻撃せず守る)。重みが無ければ ID の小さい P4 を守る。
    let setup = |profiles: &str| {
        let mut w = strip_tagged(profiles).unwrap();
        let u = spawn(&mut w, BBB, 5);
        for _ in 0..3 {
            spawn(&mut w, AAA, 3);
            spawn(&mut w, CCC, 7);
        }
        war(&mut w, BBB, AAA);
        war(&mut w, BBB, CCC);
        (w, u)
    };
    let (w, u) = setup("");
    assert_eq!(decide_daily(&w, BBB), vec![SimCommand::MoveUnit { unit: u, to: p(4) }]);
    let (w, u) = setup(r#""default": { "province_tags": { "hq": { "defend": 1 } } }"#);
    assert_eq!(decide_daily(&w, BBB), vec![SimCommand::MoveUnit { unit: u, to: p(6) }]);
    // `attack` だけでは守りの目標は変わらない。
    let (w, u) = setup(r#""default": { "province_tags": { "hq": { "attack": 2 } } }"#);
    assert_eq!(decide_daily(&w, BBB), vec![SimCommand::MoveUnit { unit: u, to: p(4) }]);

    // 平時の国境の駐屯: 重みが無ければ P4・P6 に兵力上限 1 つずつで、3 部隊目は留まる。P6 (hq) に兵力上限の
    // 2 倍を求めると、3 部隊目も P6 へ行く。
    let rally = |profiles: &str| {
        let mut w = strip_tagged(profiles).unwrap();
        let units = [spawn(&mut w, BBB, 5), spawn(&mut w, BBB, 5), spawn(&mut w, BBB, 5)];
        (decide_daily(&w, BBB), units)
    };
    let (cmds, [a, b, c]) = rally(r#""default": { "province_tags": { "hq": { "garrison": 2 } } }"#);
    assert_eq!(
        cmds,
        vec![
            SimCommand::MoveUnit { unit: a, to: p(4) },
            SimCommand::MoveUnit { unit: b, to: p(6) },
            SimCommand::MoveUnit { unit: c, to: p(6) },
        ]
    );
    let (cmds, [a, b, _]) = rally("");
    assert_eq!(
        cmds,
        vec![SimCommand::MoveUnit { unit: a, to: p(4) }, SimCommand::MoveUnit { unit: b, to: p(6) }]
    );
}

#[test]
fn tag_weights_are_validated_hashed_only_when_present_and_traced() {
    // タグの重みを書かないプロファイルはハッシュも判断も変えない。
    let plain = strip_tagged(r#""default": {}"#).unwrap();
    let empty = strip_tagged(r#""default": { "province_tags": {} }"#).unwrap();
    assert_eq!(plain.data_hash(), empty.data_hash());
    let weighted = strip_tagged(r#""default": { "province_tags": { "hq": { "attack": 1 } } }"#).unwrap();
    assert_ne!(weighted.data_hash(), plain.data_hash());
    let other = strip_tagged(r#""default": { "province_tags": { "hq": { "attack": 2 } } }"#).unwrap();
    assert_ne!(weighted.data_hash(), other.data_hash());
    assert_eq!(weighted.state_hash(), plain.state_hash());

    // default と割り当てたプロファイルはタグごと・項目ごとに重なる。
    let profiles = r#""default": { "province_tags": { "hq": { "attack": 1, "garrison": "1.5" } } },
        "bold": { "province_tags": { "hq": { "attack": 3 } } }"#;
    let w = {
        let scenario = format!(r#"{{ "rules": {{ "unit_speed": 500 }}, "ai_profiles": {{ {profiles} }} }}"#);
        let dir = write_strip(Some(&scenario), None);
        let text = std::fs::read_to_string(dir.join("data/provinces.json")).unwrap();
        let text = text.replace(r#""state_id":3}"#, r#""state_id":3,"tags":["hq"]}"#);
        std::fs::write(dir.join("data/provinces.json"), text).unwrap();
        let realms = std::fs::read_to_string(dir.join("data/realms.json")).unwrap();
        let realms = realms.replace(r#""name":"Beta","#, r#""name":"Beta","ai_profile":"bold","#);
        std::fs::write(dir.join("data/realms.json"), realms).unwrap();
        World::load_from_dir(dir).unwrap()
    };
    let hq = |r: RealmId| w.ai_profile(r).tag_weights["hq"];
    assert_eq!((hq(AAA).attack, hq(AAA).garrison), (1, Fixed::from_milli(1500)));
    assert_eq!((hq(BBB).attack, hq(BBB).defend, hq(BBB).garrison), (3, 0, Fixed::from_milli(1500)));

    // 誤り: 範囲外、未知の項目、州に無いタグ。
    for (body, needle) in [
        (r#""x": { "province_tags": { "hq": { "attack": 17 } } }"#, "province_tags.hq.attack"),
        (r#""x": { "province_tags": { "hq": { "defend": 99 } } }"#, "province_tags.hq.defend"),
        (r#""x": { "province_tags": { "hq": { "garrison": -1 } } }"#, "province_tags.hq.garrison"),
        (r#""x": { "province_tags": { "hq": { "garrison": 11 } } }"#, "province_tags.hq.garrison"),
        (r#""x": { "province_tags": { "capital": { "attack": 1 } } }"#, "province_tags.capital"),
        (r#""x": { "province_tags": { "Bad Tag": {} } }"#, "province_tags.Bad Tag"),
    ] {
        let err = strip_tagged(body).unwrap_err();
        assert!(
            matches!(&err, LoadError::InvalidAiProfile { reason, .. } if reason.contains(needle)),
            "{body}: {err}"
        );
    }
    assert!(strip_tagged(r#""x": { "province_tags": { "hq": { "atack": 1 } } }"#).is_err());

    // `--dump-ai`: 重みで変えた目標だけを `tagged` に出す (重みが無ければ出力にも出ない)。
    let run = |profiles: &str| {
        let mut w = strip_tagged(profiles).unwrap();
        spawn(&mut w, BBB, 5);
        war(&mut w, BBB, AAA);
        war(&mut w, BBB, CCC);
        set_ai(&mut w, BBB, true);
        w.set_ai_trace(true);
        steps(&mut w, DAY);
        w.take_ai_trace()
    };
    let trace = run(r#""default": { "province_tags": { "hq": { "attack": 1 } } }"#);
    let entry = trace.iter().find(|e| e.realm == "BBB").unwrap();
    let t = &entry.units.tagged;
    assert_eq!(t.len(), 1, "{t:?}");
    assert_eq!((t[0].province, t[0].kind, t[0].base_tier, t[0].tier), (7, "capture_empty", 1, 0));
    assert_eq!(t[0].tags, ["hq"]);
    let json = serde_json::to_string(entry).unwrap();
    assert!(json.contains(r#""tagged":[{"province":7"#), "{json}");
    let plain = run("");
    let json = serde_json::to_string(plain.iter().find(|e| e.realm == "BBB").unwrap()).unwrap();
    assert!(!json.contains("tagged"), "{json}");
}

// ---- M5a Step 4: 勝利点の重み ----

/// 帯状マップの P3 に VP 1、P7 に VP 10 とタグ `hq` を付け、`ai_profiles` を足したもの。
fn strip_vp(profiles: &str) -> Result<World, LoadError> {
    let scenario = format!(r#"{{ "rules": {{ "unit_speed": 500 }}, "ai_profiles": {{ {profiles} }} }}"#);
    let dir = write_strip(Some(&scenario), None);
    let provinces = r#"{"sea_rgb":[0,0,255],"provinces":[
        {"id":1,"name":"P1","rgb":[1,1,1],"state_id":1},
        {"id":2,"name":"P2","rgb":[2,2,2],"state_id":1},
        {"id":3,"name":"P3","rgb":[3,3,3],"state_id":1,"victory_points":1},
        {"id":4,"name":"P4","rgb":[4,4,4],"state_id":2},
        {"id":5,"name":"P5","rgb":[5,5,5],"state_id":2},
        {"id":6,"name":"P6","rgb":[6,6,6],"state_id":2},
        {"id":7,"name":"P7","rgb":[7,7,7],"state_id":3,"tags":["hq"],"victory_points":10},
        {"id":8,"name":"P8","rgb":[8,8,8],"state_id":4},
        {"id":9,"name":"Sea","rgb":[9,9,9],"kind":"sea"},
        {"id":10,"name":"Alps","rgb":[10,10,10],"kind":"impassable","state_id":2}]}"#;
    std::fs::write(dir.join("data/provinces.json"), provinces).unwrap();
    World::load_from_dir(dir)
}

#[test]
fn vp_weights_raise_the_priority_of_high_vp_targets() {
    // BBB の部隊は P5。P3 と P7 はどちらも空き地 (段階 1、距離同じ) → 重みが無ければ ID の小さい P3。
    let setup = |profiles: &str| {
        let mut w = strip_vp(profiles).unwrap();
        let u = spawn(&mut w, BBB, 5);
        war(&mut w, BBB, AAA);
        war(&mut w, BBB, CCC);
        (w, u)
    };
    let (w, u) = setup("");
    assert_eq!(decide_daily(&w, BBB), vec![SimCommand::MoveUnit { unit: u, to: p(3) }]);
    // VP 1 あたり 0.1 段階: P7 (VP 10) は 1 段階上がる、P3 (VP 1) は floor(0.1) = 0。
    let (w, u) = setup(r#""default": { "victory_points": { "attack": "0.1" } }"#);
    assert_eq!(w.ai_profile(BBB).vp_weight.attack, Fixed::from_milli(100));
    assert_eq!(decide_daily(&w, BBB), vec![SimCommand::MoveUnit { unit: u, to: p(7) }]);
    // 0.09 なら floor(0.9) = 0 で変わらない。`defend` だけでも攻撃の目標は変わらない。
    for body in [
        r#""default": { "victory_points": { "attack": "0.09" } }"#,
        r#""default": { "victory_points": { "defend": 5 } }"#,
    ] {
        let (w, u) = setup(body);
        assert_eq!(decide_daily(&w, BBB), vec![SimCommand::MoveUnit { unit: u, to: p(3) }], "{body}");
    }
}

#[test]
fn vp_and_tag_weights_take_the_larger_not_the_sum_and_are_traced() {
    // 空き地の占領の段階を 4 にして、上げた段階を `--dump-ai` で見る。
    let run = |profiles: &str| {
        let mut w = strip_vp(profiles).unwrap();
        spawn(&mut w, BBB, 5);
        war(&mut w, BBB, AAA);
        war(&mut w, BBB, CCC);
        set_ai(&mut w, BBB, true);
        w.set_ai_trace(true);
        steps(&mut w, DAY);
        let trace = w.take_ai_trace();
        let entry = trace.into_iter().find(|e| e.realm == "BBB").unwrap();
        entry.units.tagged.into_iter().find(|t| t.province == 7).unwrap()
    };
    // タグ 1 段階・VP 10 × 0.2 = 2 段階 → 大きい方の 2 (和の 3 ではない)。
    let t = run(r#""default": { "priorities": { "capture_empty": 4 },
        "province_tags": { "hq": { "attack": 1 } }, "victory_points": { "attack": "0.2" } }"#);
    assert_eq!((t.kind, t.base_tier, t.tier, t.victory_points), ("capture_empty", 4, 2, 10));
    assert_eq!(t.tags, ["hq"]);
    // タグの方が大きければタグの値。
    let t = run(r#""default": { "priorities": { "capture_empty": 4 },
        "province_tags": { "hq": { "attack": 3 } }, "victory_points": { "attack": "0.1" } }"#);
    assert_eq!(t.tier, 1);
    // VP だけ。
    let t = run(r#""default": { "priorities": { "capture_empty": 4 }, "victory_points": { "attack": "0.3" } }"#);
    assert_eq!((t.tier, t.victory_points), (1, 10));
    assert!(t.tags.is_empty());
    let json = serde_json::to_string(&t).unwrap();
    assert!(json.contains(r#""victory_points":10"#), "{json}");
}

#[test]
fn vp_weights_are_validated_and_hashed_only_when_present() {
    let plain = strip_vp(r#""default": {}"#).unwrap();
    let weighted = strip_vp(r#""default": { "victory_points": { "attack": "0.2" } }"#).unwrap();
    let other = strip_vp(r#""default": { "victory_points": { "attack": "0.3" } }"#).unwrap();
    assert_ne!(plain.data_hash(), weighted.data_hash());
    assert_ne!(weighted.data_hash(), other.data_hash());
    assert!(plain.ai_profile(BBB).vp_weight.is_zero());
    for body in [
        r#""default": { "victory_points": { "attack": 17 } }"#,
        r#""default": { "victory_points": { "defend": -1 } }"#,
        r#""default": { "victory_points": { "atack": 1 } }"#,
    ] {
        assert!(strip_vp(body).is_err(), "{body}");
    }
    // プロファイルの JSON (`--dump-ai` の profile) に書かないときは出ない。
    let json = serde_json::to_string(&plain.ai_profile(BBB)).unwrap();
    assert!(!json.contains("vp_weight"), "{json}");
    use crate::ai_profile::AiVpWeight;
    assert_eq!(AiVpWeight::steps(Fixed::from_milli(200), 10), 2);
    assert_eq!(AiVpWeight::steps(Fixed::from_milli(199), 10), 1);
    assert_eq!(AiVpWeight::steps(Fixed::from_int(16), 10_000), 16);
    assert_eq!(AiVpWeight::steps(Fixed::ZERO, 10), 0);
}

// ---- M5a Step 4: 宣戦の閾値の揺らぎ ----

#[test]
fn war_margin_jitter_is_drawn_once_per_match_from_the_seed_and_saved() {
    let load = |profiles: &str| {
        let scenario = format!(
            r#"{{ "rules": {{ "unit_speed": 500, "ai_declare_war": true }}, "ai_profiles": {{ {profiles} }} }}"#
        );
        World::load_from_dir(write_strip(Some(&scenario), None)).unwrap()
    };
    let run = |w: &World, seed: u64| {
        let mut w = w.clone();
        w.reseed(seed);
        set_ai(&mut w, BBB, true);
        steps(&mut w, 2 * DAY);
        w
    };
    // 書かないシナリオは引かない (乱数も消費しない)。
    let plain = load(r#""default": {}"#);
    let a = run(&plain, 1);
    assert!(a.ai_war_jitter().is_empty());
    let zero = load(r#""default": { "war_margin_jitter": 0 }"#);
    assert_eq!(run(&zero, 1).state_hash(), a.state_hash());
    assert_eq!(run(&zero, 1).rng().state(), a.rng().state());

    let jitter = load(r#""default": { "war_margin_jitter": "0.3" }"#);
    let b = run(&jitter, 1);
    let u = b.ai_war_jitter().to_vec();
    assert_eq!(u.len(), b.realms.len());
    assert!(u.iter().all(|v| v.abs() <= Fixed::ONE), "{u:?}");
    // 1 回だけ引く (日が進んでも変わらない)。同じシードなら同じ、違うシードなら (ほぼ) 違う。
    let mut later = b.clone();
    steps(&mut later, 5 * DAY);
    assert_eq!(later.ai_war_jitter(), &u[..]);
    assert_eq!(run(&jitter, 1).ai_war_jitter(), &u[..]);
    assert_ne!(run(&jitter, 2).ai_war_jitter(), &u[..]);
    // 実際の閾値 = war_margin × (1 + 0.3 × u)。
    let profile = b.ai_profile(BBB);
    assert_eq!(profile.war_margin_jitter, Fixed::from_milli(300));
    let expected = profile.war_margin * (Fixed::ONE + Fixed::from_milli(300) * u[usize::from(BBB.0)]);
    assert_eq!(b.ai_war_margin(BBB, &profile), expected);
    assert_eq!(plain.ai_war_margin(BBB, &plain.ai_profile(BBB)), plain.ai_profile(BBB).war_margin);
    // 書いた値は data_hash に入る。
    assert_ne!(plain.data_hash(), jitter.data_hash());
    // 範囲の検証。
    let scenario = r#"{ "rules": { "unit_speed": 500 }, "ai_profiles": { "default": { "war_margin_jitter": "1.5" } } }"#;
    assert!(World::load_from_dir(write_strip(Some(scenario), None)).is_err());

    // セーブ: 引いた値をまたぐ継続軌跡、v6 には書けない、件数・範囲の検査。
    let setup = |w: &mut World| {
        set_ai(w, BBB, true);
        set_ai(w, CCC, true);
    };
    assert_save_load_trajectory_eq(&jitter, setup, 2 * DAY, 3 * DAY);
    let text = b.to_save().to_json_pretty();
    assert!(text.contains("\"ai_war_jitter\""), "{text}");
    let reject = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        f(&mut v);
        let err = jitter.clone().apply_save(&WorldSave::from_json(&v.to_string()).unwrap()).unwrap_err();
        assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    };
    reject(&|v| v["save_format_version"] = 6.into());
    reject(&|v| v["ai_war_jitter"] = serde_json::json!(["0.5"]));
    reject(&|v| v["ai_war_jitter"][1] = serde_json::json!("1.5"));
    let mut ok = jitter.clone();
    ok.apply_save(&WorldSave::from_json(&text).unwrap()).unwrap();
    assert_eq!(ok.ai_war_jitter(), &u[..]);
}

// ---- Wave 1 Step 1-A: run_ai 内の AiDay / DiplomacySnapshot 無効化回帰テスト ----

#[test]
fn run_ai_rebuilds_diplomacy_snapshot_after_unit_disbanded_and_keeps_recruiting_realm_active() {
    let scenario = r#"{
        "rules": {
            "unit_speed": 500,
            "initial_stockpile": 100,
            "recruit_cost": 60,
            "recruit_initial_strength": 60,
            "diplomacy": { "break_truce_days": 90, "coalition_threshold": 0.90, "max_allies": 2 }
        },
        "ai_profiles": {
            "default": {
                "declare_war": false,
                "recruit": false,
                "alliance": { "propose": true, "threat_ratio": 0.90, "threshold": 50 }
            },
            "recruiter": {
                "declare_war": false,
                "recruit": true,
                "alliance": { "propose": false }
            }
        }
    }"#;
    let dir = write_strip(Some(scenario), None);
    // CCC (RealmId(3)) に recruiter プロファイルを割り当てる。
    let realms_path = dir.join("data/realms.json");
    let realms_json = std::fs::read_to_string(&realms_path).unwrap();
    let patched_realms = realms_json.replace(
        r#""tag":"CCC""#,
        r#""tag":"CCC","ai_profile":"recruiter""#,
    );
    assert_ne!(realms_json, patched_realms, "CCC のプロファイル差し替えに成功すること");
    std::fs::write(&realms_path, patched_realms).unwrap();

    let mut w = World::load_from_dir(dir).unwrap();
    // P1..=P6 AAA (6/8), P7 CCC (1/8、本来の所有も CCC なので編成可能), P8 DDD (1/8)。BBB は陸地 0。
    for id in 4..=6u16 {
        apply(&mut w, SimCommand::SetController { province: p(id), realm: AAA });
    }
    // BBB に AAA 領内 (P1) の 1 部隊だけ残す (退避先なし -> BreakAlliance で UnitDisbanded のみ発火)。
    let b_unit = spawn(&mut w, BBB, 1);
    apply(&mut w, SimCommand::FormAlliance { a: AAA, b: BBB });
    assert!(!w.is_realm_eliminated(BBB), "BreakAlliance 前は部隊がいるため未脱落");

    // 1936-01-31 まで進める (次の 1 日で月初 1936-02-01 の run_ai が走る)。
    steps(&mut w, 30 * DAY);
    assert!(!w.is_realm_eliminated(BBB));

    // 対照群: AAA が同盟を破棄しない場合、DDD の外交候補に BBB が含まれることを確認。
    let mut w_before = w.clone();
    w_before.set_ai_trace(true);
    set_ai(&mut w_before, DDD, true);
    steps(&mut w_before, DAY);
    let tr_before = w_before.take_ai_trace();
    let ddd_before = tr_before
        .iter()
        .find(|t| t.realm == "DDD")
        .and_then(|t| t.diplomacy.as_ref())
        .expect("対照群の DDD 外交トレース");
    assert!(
        ddd_before.candidates.iter().any(|c| c.target == "BBB"),
        "対照群では BBB が未脱落として外交候補に含まれる: {:?}",
        ddd_before.candidates
    );

    // 本番: 同一日の run_ai ループで AAA(破棄→UnitDisbanded) -> CCC(陸地あり・部隊0から編成) -> DDD(外交判定)。
    w.set_ai_trace(true);
    set_ai(&mut w, AAA, true);
    set_ai(&mut w, CCC, true);
    set_ai(&mut w, DDD, true);
    let events = steps(&mut w, DAY);

    assert!(
        events.iter().any(|e| matches!(e, WorldEvent::UnitDisbanded { unit } if *unit == b_unit)),
        "BreakAlliance で UnitDisbanded が発火すること: {events:?}"
    );
    assert!(
        !events.iter().any(|e| matches!(
            e,
            WorldEvent::UnitExpelled { .. }
                | WorldEvent::WarEnded { .. }
                | WorldEvent::ProvinceControllerChanged { .. }
                | WorldEvent::RealmParentChanged { .. }
                | WorldEvent::RealmAnnexed { .. }
                | WorldEvent::RealmEliminated { .. }
        )),
        "UnitDisbanded 以外の再構築トリガが発火しない状態で検証すること: {events:?}"
    );
    assert!(
        events.iter().any(|e| matches!(e, WorldEvent::UnitRecruited { owner, .. } if *owner == CCC)),
        "CCC が同一日ループ内で RecruitUnit を実行すること: {events:?}"
    );
    assert!(!w.is_realm_eliminated(CCC));
    assert!(w.is_realm_eliminated(BBB));

    let trace = w.take_ai_trace();
    let ddd_dip = trace
        .iter()
        .find(|t| t.realm == "DDD")
        .and_then(|t| t.diplomacy.as_ref())
        .expect("DDD の外交トレース");
    assert!(
        !ddd_dip.candidates.iter().any(|c| c.target == "BBB"),
        "UnitDisbanded 直後にスナップショットが再構築され、BBB が外交候補から外れること: {:?}",
        ddd_dip.candidates
    );
    assert!(
        ddd_dip.candidates.iter().any(|c| c.target == "CCC"),
        "編成した CCC は非脱落のまま外交候補に含まれること: {:?}",
        ddd_dip.candidates
    );
}
