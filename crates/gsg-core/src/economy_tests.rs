//! `economy.rs` (資源・補充・編成・勝敗) の単体テスト (`units_tests.rs` の帯状マップを使う)。
//!
//! ```text
//! P1 P2 P3 | P4 P5 P6 | P7 | P8   (AAA | BBB | CCC | DDD、陸 8。P9 海、P10 通行不可 (BBB 領))
//! ```
//! `tick_unit = hour` なので 24 tick で 1 日。

use crate::command::SimCommand;
use crate::fixed::Fixed;
use crate::save::{SaveError, WorldSave};
use crate::test_support::assert_save_load_trajectory_eq;
use crate::types::{CommandError, LoadError, MatchEndReason, ProvinceKind, RealmId, UnitId, WorldEvent};
use crate::units::tests::{apply, controller, mv, p, set_parent, spawn, war, write_strip, AAA, BBB, CCC};
use crate::world::World;

const DAY: u64 = 24;

fn f(n: i64) -> Fixed {
    Fixed::from_int(n)
}

/// `rules` (JSON オブジェクトの中身) を足した帯状マップ。`unit_speed` は 500。
fn eco(rules: &str, units: Option<&str>) -> World {
    let scenario = format!(r#"{{ "rules": {{ "unit_speed": 500 {}{} }} }}"#, if rules.is_empty() { "" } else { "," }, rules);
    World::load_from_dir(write_strip(Some(&scenario), units)).unwrap()
}

/// `realms.json` を差し替えた帯状マップ。
fn eco_realms(rules: &str, realms: &str) -> Result<World, LoadError> {
    let scenario = format!(r#"{{ "rules": {{ "unit_speed": 500, {rules} }} }}"#);
    let dir = write_strip(Some(&scenario), None);
    std::fs::write(dir.join("data/realms.json"), realms).unwrap();
    World::load_from_dir(dir)
}

fn steps(w: &mut World, n: u64) -> Vec<WorldEvent> {
    let mut events = Vec::new();
    for _ in 0..n {
        events.extend(w.step());
    }
    events
}

fn recruit(w: &mut World, owner: RealmId, at: u16) -> Result<Vec<WorldEvent>, CommandError> {
    w.apply_command(SimCommand::RecruitUnit { owner, province: p(at), unit_type: None })
        .map(|r| r.events)
}

fn set_controller(w: &mut World, province: u16, realm: RealmId) {
    apply(w, SimCommand::SetController { province: p(province), realm });
}

fn strength(w: &World, id: u32) -> Fixed {
    w.unit(UnitId(id)).unwrap().strength
}

fn match_events(events: &[WorldEvent]) -> Vec<WorldEvent> {
    events
        .iter()
        .filter(|e| matches!(e, WorldEvent::MatchEnded { .. }))
        .cloned()
        .collect()
}

// ---- 無効時 (M3c 互換) ----

#[test]
fn without_resource_rules_the_mechanism_is_disabled() {
    let mut w = eco("", Some(r#"[{"owner":"AAA","province":1,"strength":50}]"#));
    assert!(!w.resources_enabled());
    assert!(!w.scenario().rules.victory_enabled());
    steps(&mut w, 3 * DAY);
    for r in 0..5 {
        assert_eq!(w.stockpile(RealmId(r)), Fixed::ZERO);
    }
    assert_eq!(w.daily_income(AAA), Fixed::ZERO);
    // 回復は M3c どおり無料 (既定 5/日)。
    assert_eq!(strength(&w, 1), f(65));
    assert!(matches!(recruit(&mut w, AAA, 1), Err(CommandError::RecruitDisabled)));
    assert!(w.match_outcome().is_none());
}

// ---- 収入 ----

#[test]
fn income_is_paid_daily_per_directly_controlled_land_and_capped() {
    let mut w = eco(
        r#""base_daily_income": 1, "province_daily_income": 2, "max_stockpile": 20"#,
        None,
    );
    assert!(w.resources_enabled());
    // CCC は BBB の傀儡になっても、自分が支配する P7 の分を自分で得る。
    set_parent(&mut w, CCC, Some(BBB));
    assert_eq!(w.daily_income(AAA), f(7));
    assert_eq!(w.daily_income(CCC), f(3));

    steps(&mut w, DAY - 1);
    assert_eq!(w.stockpile(AAA), Fixed::ZERO, "日付が変わるまでは収入なし");
    steps(&mut w, 1);
    assert_eq!(w.stockpile(AAA), f(7));
    assert_eq!(w.stockpile(BBB), f(7), "P10 (通行不可) は数えない");
    assert_eq!(w.stockpile(CCC), f(3));
    assert_eq!(w.stockpile(RealmId(0)), Fixed::ZERO, "無所属は収入なし");
    steps(&mut w, DAY);
    assert_eq!(w.stockpile(AAA), f(14));
    steps(&mut w, DAY);
    assert_eq!(w.stockpile(AAA), f(20), "max_stockpile で頭打ち");
    steps(&mut w, DAY);
    assert_eq!(w.stockpile(AAA), f(20));

    // 陸地を失った Realm は基本収入も得ない。
    set_controller(&mut w, 7, BBB);
    let before = w.stockpile(CCC);
    steps(&mut w, DAY);
    assert_eq!(w.stockpile(CCC), before);
    assert_eq!(w.daily_income(CCC), Fixed::ZERO);
}

#[test]
fn realms_json_stockpile_overrides_initial_stockpile_and_is_validated() {
    let realms = |aaa: &str| {
        format!(
            r#"[{{"tag":"AAA","name":"Alpha","color":[200,0,0]{aaa}}},
                {{"tag":"BBB","name":"Beta","color":[0,200,0]}},
                {{"tag":"CCC","name":"Gamma","color":[0,0,200]}},
                {{"tag":"DDD","name":"Delta","color":[200,200,0]}}]"#
        )
    };
    let w = eco_realms(r#""initial_stockpile": 3, "max_stockpile": 50"#, &realms(r#","stockpile":12.5"#)).unwrap();
    assert_eq!(w.stockpile(AAA), Fixed::from_milli(12_500));
    assert_eq!(w.stockpile(BBB), f(3));
    assert_eq!(w.stockpile(RealmId(0)), Fixed::ZERO);

    // realms.json の stockpile だけでも資源の仕組みは有効になる。
    let scenario_free = write_strip(None, None);
    std::fs::write(scenario_free.join("data/realms.json"), realms(r#","stockpile":5"#)).unwrap();
    let w = World::load_from_dir(scenario_free).unwrap();
    assert!(w.resources_enabled());
    assert_eq!((w.stockpile(AAA), w.stockpile(BBB)), (f(5), Fixed::ZERO));

    for bad in [r#","stockpile":-1"#, r#","stockpile":51"#] {
        let err = eco_realms(r#""max_stockpile": 50"#, &realms(bad)).unwrap_err();
        assert!(matches!(err, LoadError::InvalidRealmStockpile { ref tag, .. } if tag == "AAA"), "{err}");
    }
}

// ---- 補充 ----

#[test]
fn reinforcement_pays_in_unit_id_order_and_partially_reinforces_the_last_affordable_unit() {
    let units = r#"[{"owner":"AAA","province":1,"strength":90},
                    {"owner":"AAA","province":2,"strength":90},
                    {"owner":"AAA","province":3,"strength":90},
                    {"owner":"BBB","province":4,"strength":90}]"#;
    let mut w = eco(r#""reinforce_cost_per_strength": 2, "initial_stockpile": 13"#, Some(units));
    steps(&mut w, DAY);
    // 回復 5 × 2 = 10。ユニット 1 は全額、ユニット 2 は残り 3 で 1.5 だけ、ユニット 3 は回復しない。
    assert_eq!(strength(&w, 1), f(95));
    assert_eq!(strength(&w, 2), Fixed::from_milli(91_500));
    assert_eq!(strength(&w, 3), f(90));
    assert_eq!(w.stockpile(AAA), Fixed::ZERO);
    // 所有国ごとに別の資源 (BBB は自分の 13 から払う)。
    assert_eq!(strength(&w, 4), f(95));
    assert_eq!(w.stockpile(BBB), f(3));
    // 資源が尽きたら誰も回復しない。
    steps(&mut w, DAY);
    assert_eq!((strength(&w, 1), strength(&w, 3)), (f(95), f(90)));
    // 上限までの分だけ払う (BBB: 残り 5 のうち 3 で 1.5)。
    assert_eq!(strength(&w, 4), Fixed::from_milli(96_500));
    assert_eq!(w.stockpile(BBB), Fixed::ZERO);
}

#[test]
fn income_comes_before_reinforcement_on_the_same_day() {
    let units = r#"[{"owner":"AAA","province":1,"strength":90}]"#;
    let mut w = eco(r#""reinforce_cost_per_strength": 1, "base_daily_income": 4"#, Some(units));
    steps(&mut w, DAY);
    assert_eq!(strength(&w, 1), f(94), "その日の収入 4 で補充する");
    assert_eq!(w.stockpile(AAA), Fixed::ZERO);
    // 満タンのユニットには払わない。
    steps(&mut w, 2 * DAY);
    assert_eq!(strength(&w, 1), f(100));
    assert_eq!(w.stockpile(AAA), f(2));
}

// ---- 編成 ----

#[test]
fn recruit_pays_cost_and_creates_a_unit_with_the_configured_strength() {
    let mut w = eco(
        r#""recruit_cost": 30, "recruit_initial_strength": 40, "initial_stockpile": 50"#,
        None,
    );
    w.check_recruit(AAA, p(1)).unwrap();
    let events = recruit(&mut w, AAA, 1).unwrap();
    let id = UnitId(1);
    assert_eq!(
        events,
        vec![WorldEvent::UnitRecruited { unit: id, owner: AAA, province: p(1), cost: f(30) }]
    );
    assert_eq!(w.unit(id).unwrap().strength, f(40));
    assert_eq!(w.unit(id).unwrap().location, p(1));
    assert_eq!(w.stockpile(AAA), f(20));
    assert_eq!(w.next_unit_id(), 2);

    let before = w.to_save();
    let err = recruit(&mut w, AAA, 2).unwrap_err();
    assert!(
        matches!(err, CommandError::InsufficientStockpile { realm: AAA, need, have } if need == f(30) && have == f(20)),
        "{err}"
    );
    assert_eq!(w.to_save(), before, "拒否されたコマンドは World を変えない");
}

#[test]
fn recruit_is_rejected_on_enemy_occupied_puppet_non_land_and_battle_provinces() {
    let mut w = eco(r#""recruit_cost": 10, "initial_stockpile": 100"#, None);
    set_parent(&mut w, CCC, Some(AAA));
    war(&mut w, AAA, BBB);
    // P2 は AAA 領だが BBB が占領中。
    set_controller(&mut w, 2, BBB);
    // P4 で戦闘を起こす (AAA ユニットが P3 から BBB ユニットのいる P4 へ攻撃)。
    let a = spawn(&mut w, AAA, 3);
    spawn(&mut w, BBB, 4);
    mv(&mut w, a, 4).unwrap();
    steps(&mut w, 3);
    assert!(w.battle_at(p(4)).is_some());
    let before = w.to_save();

    let not_controlled = |e: CommandError, prov: u16, realm: RealmId| {
        matches!(e, CommandError::ProvinceNotControlled { province, realm: r } if province == p(prov) && r == realm)
    };
    assert!(not_controlled(recruit(&mut w, AAA, 2).unwrap_err(), 2, AAA), "敵の占領地");
    assert!(not_controlled(recruit(&mut w, AAA, 5).unwrap_err(), 5, AAA), "敵の領土");
    assert!(not_controlled(recruit(&mut w, AAA, 7).unwrap_err(), 7, AAA), "傀儡の領土 (直接の支配が必要)");
    assert!(matches!(recruit(&mut w, BBB, 4).unwrap_err(), CommandError::BattleInProgress(pr) if pr == p(4)));
    assert!(matches!(
        recruit(&mut w, AAA, 9).unwrap_err(),
        CommandError::NonLandProvince { kind: ProvinceKind::Sea, .. }
    ));
    assert!(matches!(
        recruit(&mut w, BBB, 10).unwrap_err(),
        CommandError::NonLandProvince { kind: ProvinceKind::Impassable, .. }
    ));
    assert!(matches!(recruit(&mut w, RealmId(0), 1).unwrap_err(), CommandError::ReservedRealm));
    assert!(matches!(recruit(&mut w, RealmId(9), 1).unwrap_err(), CommandError::UnknownRealm(_)));
    assert_eq!(w.to_save(), before);

    // 既定 (`recruit_in_occupied` 省略) では、占領した側も占領地 (所有していない土地) では編成できない。
    assert!(matches!(
        recruit(&mut w, BBB, 2).unwrap_err(),
        CommandError::ProvinceNotOwned { province, realm: BBB } if province == p(2)
    ));
    assert_eq!(w.to_save(), before);
}

#[test]
fn recruit_in_occupied_allows_recruiting_on_occupied_land_and_is_hashed_only_when_specified() {
    let setup = |rules: &str| {
        let mut w = eco(rules, None);
        war(&mut w, AAA, BBB);
        set_controller(&mut w, 2, BBB); // P2 は AAA 領だが BBB が占領中
        w
    };
    let base = r#""recruit_cost": 10, "initial_stockpile": 100"#;
    let default = setup(base);
    let off = setup(&format!(r#"{base}, "recruit_in_occupied": false"#));
    let mut on = setup(&format!(r#"{base}, "recruit_in_occupied": true"#));
    assert!(!default.scenario.rules.recruit_in_occupied());
    assert_ne!(default.data_hash(), off.data_hash(), "指定したときだけ data_hash に入る");
    assert_ne!(off.data_hash(), on.data_hash());
    assert!(matches!(off.check_recruit(BBB, p(2)), Err(CommandError::ProvinceNotOwned { .. })));

    // 有効なら占領地で編成できる。支配していない土地 (所有していても敵が占領中) は従来どおり拒否。
    recruit(&mut on, BBB, 2).unwrap();
    assert_eq!(on.units().last().unwrap().location, p(2));
    assert_eq!(on.stockpile(BBB), f(90));
    assert!(matches!(
        on.check_recruit(AAA, p(2)),
        Err(CommandError::ProvinceNotControlled { realm: AAA, .. })
    ));
    on.check_recruit(AAA, p(1)).unwrap();
}

// ---- 勝敗 ----

#[test]
fn land_ratio_victory_is_decided_at_the_end_of_the_day_and_never_overwritten() {
    let mut w = eco(r#""victory_land_ratio": 0.5"#, None);
    assert_eq!(w.land_province_count(), 8);
    assert_eq!(w.side_land_ratio(AAA), Fixed::from_milli(375));
    set_controller(&mut w, 4, AAA);
    assert_eq!(w.side_land_ratio(AAA), Fixed::from_milli(500));
    let events = steps(&mut w, DAY - 1);
    assert!(match_events(&events).is_empty());
    assert!(w.match_outcome().is_none());
    let events = steps(&mut w, 1);
    assert_eq!(
        match_events(&events),
        vec![WorldEvent::MatchEnded { winner: Some(AAA), reason: MatchEndReason::LandControl }]
    );
    // MatchEnded は日次処理の最後 (DayChanged の後)。
    let day = events.iter().position(|e| matches!(e, WorldEvent::DayChanged { .. })).unwrap();
    let end = events.iter().position(|e| matches!(e, WorldEvent::MatchEnded { .. })).unwrap();
    assert!(day < end);
    let outcome = *w.match_outcome().unwrap();
    assert_eq!((outcome.winner, outcome.reason, outcome.tick), (Some(AAA), MatchEndReason::LandControl, DAY));

    // その後 BBB が圧倒しても上書きしない (シミュレーションは続く)。
    for prov in 1..=8 {
        set_controller(&mut w, prov, BBB);
    }
    let events = steps(&mut w, 3 * DAY);
    assert!(match_events(&events).is_empty());
    assert_eq!(*w.match_outcome().unwrap(), outcome);
    assert_eq!(w.clock().tick, 4 * DAY);
}

#[test]
fn land_ratio_counts_the_whole_side_and_ties_go_to_the_lower_realm_id() {
    // 傀儡 CCC の P7 は宗主 BBB の陣営に数える (4/8)。
    let mut w = eco(r#""victory_land_ratio": 0.5"#, None);
    set_parent(&mut w, CCC, Some(BBB));
    assert_eq!(w.side_land_ratio(CCC), Fixed::from_milli(500), "傀儡を渡すと陣営の値");
    let events = steps(&mut w, DAY);
    assert_eq!(
        match_events(&events),
        vec![WorldEvent::MatchEnded { winner: Some(BBB), reason: MatchEndReason::LandControl }]
    );

    // AAA と BBB がともに 3/8 で閾値以上 → 同率は ID の小さい AAA。
    let mut w = eco(r#""victory_land_ratio": 0.375"#, None);
    steps(&mut w, DAY);
    assert_eq!(w.match_outcome().unwrap().winner, Some(AAA));
    // 閾値以上が複数なら支配率の高い方。
    let mut w = eco(r#""victory_land_ratio": 0.3"#, None);
    set_controller(&mut w, 3, BBB);
    steps(&mut w, DAY);
    assert_eq!(w.match_outcome().unwrap().winner, Some(BBB));
}

#[test]
fn elimination_wins_when_every_other_side_has_lost_its_land() {
    let mut w = eco(r#""victory_land_ratio": 1"#, None);
    for prov in 4..=7 {
        set_controller(&mut w, prov, AAA);
    }
    // P8 は誰も支配していない (分母には数える) ので AAA の支配率は 7/8 で閾値未満。
    w.provinces[8].controller = None;
    let events = steps(&mut w, DAY);
    assert_eq!(
        match_events(&events),
        vec![WorldEvent::MatchEnded { winner: Some(AAA), reason: MatchEndReason::Elimination }]
    );
}

#[test]
fn max_days_picks_the_highest_ratio_and_breaks_ties_by_realm_id() {
    let mut w = eco(r#""victory_land_ratio": 1, "max_days": 2"#, None);
    steps(&mut w, DAY);
    assert!(w.match_outcome().is_none(), "1 日目は上限前");
    let events = steps(&mut w, DAY);
    assert_eq!(
        match_events(&events),
        vec![WorldEvent::MatchEnded { winner: Some(AAA), reason: MatchEndReason::TimeLimit }],
        "AAA と BBB が同率 (3/8) → ID の小さい AAA"
    );
    assert_eq!(w.match_outcome().unwrap().tick, 2 * DAY);

    let mut w = eco(r#""victory_land_ratio": 1, "max_days": 2"#, None);
    set_controller(&mut w, 1, BBB);
    steps(&mut w, 2 * DAY);
    assert_eq!(w.match_outcome().unwrap().winner, Some(BBB));
    assert_eq!(w.match_outcome().unwrap().reason, MatchEndReason::TimeLimit);
}

// ---- 一括進行 ----

/// `step_n` と `step` の繰り返しが、状態・イベント列 (`TickAdvanced` を除く) とも一致する。
fn assert_bulk_equals_stepping(base: &World, setup: impl Fn(&mut World), n: u32) {
    let mut bulk = base.clone();
    setup(&mut bulk);
    let mut single = bulk.clone();
    let bulk_events: Vec<WorldEvent> = bulk
        .step_n(n)
        .unwrap()
        .into_iter()
        .filter(|e| !matches!(e, WorldEvent::TickAdvanced { .. }))
        .collect();
    let single_events: Vec<WorldEvent> = steps(&mut single, u64::from(n))
        .into_iter()
        .filter(|e| !matches!(e, WorldEvent::TickAdvanced { .. }))
        .collect();
    assert_eq!(bulk_events, single_events);
    assert_eq!(bulk.state_hash(), single.state_hash());
    assert_eq!(bulk.to_save(), single.to_save());
}

#[test]
fn step_n_matches_repeated_step_with_income_cap_partial_reinforcement_and_max_days() {
    let units = r#"[{"owner":"AAA","province":1,"strength":40},
                    {"owner":"AAA","province":2,"strength":60},
                    {"owner":"BBB","province":4,"strength":35}]"#;
    let rules = r#""base_daily_income": 1, "province_daily_income": "0.75", "max_stockpile": 9,
                   "reinforce_cost_per_strength": "1.5", "victory_land_ratio": 1, "max_days": 4"#;
    // 移動も戦闘もない (一括進行の経路) 状態で、上限・部分補充・max_days の決着をまたぐ。
    let w = eco(rules, Some(units));
    assert_bulk_equals_stepping(&w, |_| {}, (6 * DAY + 7) as u32);
    let mut done = w.clone();
    done.step_n((6 * DAY) as u32).unwrap();
    assert_eq!(done.match_outcome().unwrap().reason, MatchEndReason::TimeLimit);
    assert!(done.stockpile(AAA) <= f(9));

    // 途中から移動・戦闘が入る場合と、tick_unit = day のシナリオ。
    assert_bulk_equals_stepping(
        &w,
        |w| {
            war(w, AAA, BBB);
            let a = UnitId(1);
            mv(w, a, 5).unwrap();
        },
        (5 * DAY) as u32,
    );
    let day_scenario = format!(r#"{{ "tick_unit": "day", "rules": {{ "unit_speed": 500, {rules} }} }}"#);
    let w = World::load_from_dir(write_strip(Some(&day_scenario), Some(units))).unwrap();
    assert_bulk_equals_stepping(&w, |_| {}, 10);
}

// ---- セーブ／ロード ----

#[test]
fn save_load_mid_income_reinforcement_and_recruitment_continues_identically() {
    let units = r#"[{"owner":"AAA","province":3,"strength":70},
                    {"owner":"BBB","province":4,"strength":60}]"#;
    let rules = r#""base_daily_income": 2, "province_daily_income": 1, "max_stockpile": 40,
                   "reinforce_cost_per_strength": 1, "recruit_cost": 6, "initial_stockpile": 8,
                   "recruit_initial_strength": 60"#;
    let w = eco(rules, Some(units));
    let setup = |w: &mut World| {
        war(w, AAA, BBB);
        recruit(w, AAA, 1).unwrap();
        recruit(w, BBB, 6).unwrap();
        // AAA の編成ユニットが P4 (BBB ユニット) へ攻撃し、戦闘・補充・収入が重なる。
        let id = w.units().last().unwrap().id;
        mv(w, UnitId(id.0 - 1), 4).unwrap();
    };
    // 1 日目の途中 (収入前) と、補充が続いている 2 日目の途中で止める。
    let mut probe = w.clone();
    setup(&mut probe);
    steps(&mut probe, 10);
    assert_eq!(probe.battles().len(), 1, "tick 10 は戦闘中");
    let events = assert_save_load_trajectory_eq(&w, setup, 10, 3 * DAY);
    assert!(events
        .iter()
        .any(|e| matches!(e, WorldEvent::BattleEnded { .. } | WorldEvent::UnitRetreated { .. })));
    assert_save_load_trajectory_eq(&w, setup, DAY + 5, 2 * DAY);

    // 資源の値そのものがロード後も一致する。
    let mut a = w.clone();
    setup(&mut a);
    steps(&mut a, DAY + 5);
    let mut b = w.clone();
    b.apply_save(&WorldSave::from_json(&a.to_save().to_json_pretty()).unwrap()).unwrap();
    for r in 0..5 {
        assert_eq!(b.stockpile(RealmId(r)), a.stockpile(RealmId(r)));
    }
}

#[test]
fn save_load_after_match_ended_keeps_the_outcome() {
    let w = eco(r#""victory_land_ratio": 0.375, "base_daily_income": 1"#, None);
    let events = assert_save_load_trajectory_eq(&w, |_| {}, DAY + 3, 2 * DAY);
    assert!(match_events(&events).is_empty(), "決着後は再び MatchEnded を出さない");
    let mut a = w.clone();
    steps(&mut a, DAY + 3);
    let save = a.to_save();
    assert_eq!(save.match_outcome, a.match_outcome().copied());
    assert!(save.match_outcome.is_some());
    let mut b = w.clone();
    b.apply_save(&save).unwrap();
    assert_eq!(b.match_outcome(), a.match_outcome());
}

#[test]
fn tampered_stockpile_or_outcome_is_rejected_and_world_is_untouched() {
    use serde_json::Value;
    let mut w = eco(r#""base_daily_income": 1, "max_stockpile": 5"#, None);
    steps(&mut w, DAY);
    let save = w.to_save();
    let tampered = |edit: &dyn Fn(&mut Value)| {
        let mut v: Value = serde_json::from_str(&save.to_json_pretty()).unwrap();
        edit(&mut v);
        let s = WorldSave::from_json(&v.to_string()).unwrap();
        let mut target = w.clone();
        let before = target.to_save();
        let r = target.apply_save(&s);
        assert_eq!(target.to_save(), before);
        r
    };
    // 値を変えると state_hash が合わない。
    assert!(matches!(
        tampered(&|v| v["realms"][1]["stockpile"] = "2".into()),
        Err(SaveError::StateHashMismatch { .. })
    ));
    // 負・上限超過・無所属の資源・勝敗判定のないシナリオの決着は不正。
    for edit in [
        &(|v: &mut Value| v["realms"][1]["stockpile"] = "-1".into()) as &dyn Fn(&mut Value),
        &|v: &mut Value| v["realms"][1]["stockpile"] = "6".into(),
        &|v: &mut Value| v["realms"][0]["stockpile"] = "1".into(),
        &|v: &mut Value| {
            v["match_outcome"] = serde_json::json!({ "winner": 1, "reason": "land_control", "tick": 1 })
        },
    ] {
        assert!(matches!(tampered(edit), Err(SaveError::Invalid { .. })));
    }
}

// ---- data_hash ----

#[test]
fn new_rules_realm_stockpile_and_resource_label_are_part_of_data_hash_only_when_specified() {
    let plain = eco("", None);
    let base = plain.data_hash();
    for rules in [
        r#""initial_stockpile": 1"#,
        r#""max_stockpile": 1"#,
        r#""base_daily_income": 1"#,
        r#""province_daily_income": 1"#,
        r#""reinforce_cost_per_strength": 1"#,
        r#""recruit_cost": 1"#,
        r#""recruit_initial_strength": 1"#,
        r#""victory_land_ratio": 1"#,
        r#""victory_land_ratio": 1, "max_days": 3"#,
    ] {
        assert_ne!(eco(rules, None).data_hash(), base, "{rules}");
    }
    assert_ne!(
        eco(r#""victory_land_ratio": 1, "max_days": 3"#, None).data_hash(),
        eco(r#""victory_land_ratio": 1"#, None).data_hash()
    );

    let with_label = |label: &str| {
        let scenario = format!(r#"{{ "labels": {{ "resource": "{label}" }}, "rules": {{ "unit_speed": 500 }} }}"#);
        World::load_from_dir(write_strip(Some(&scenario), None)).unwrap()
    };
    assert_eq!(with_label("物資").data_hash(), base, "既定値は書かない");
    assert_ne!(with_label("金").data_hash(), base);
    assert_eq!(with_label("金").scenario().labels.resource, "金");

    let dir = write_strip(Some(r#"{ "rules": { "unit_speed": 500 } }"#), None);
    std::fs::write(
        dir.join("data/realms.json"),
        r#"[{"tag":"AAA","name":"Alpha","color":[200,0,0],"stockpile":1},
            {"tag":"BBB","name":"Beta","color":[0,200,0]},
            {"tag":"CCC","name":"Gamma","color":[0,0,200]},
            {"tag":"DDD","name":"Delta","color":[200,200,0]}]"#,
    )
    .unwrap();
    assert_ne!(World::load_from_dir(dir).unwrap().data_hash(), base);
}

#[test]
fn stockpile_and_outcome_are_part_of_state_hash() {
    let mut w = eco(r#""victory_land_ratio": 0.375"#, None);
    let h0 = w.state_hash();
    let mut other = w.clone();
    other.add_stockpile(AAA, Fixed::from_milli(1));
    assert_ne!(other.state_hash(), h0);
    steps(&mut w, DAY);
    let mut undecided = w.clone();
    undecided.match_outcome = None;
    assert_ne!(undecided.state_hash(), w.state_hash());
}

// ---- 脱落 (M4a Step 7) ----

fn eliminated_events(events: &[WorldEvent]) -> Vec<RealmId> {
    events
        .iter()
        .filter_map(|e| match e {
            WorldEvent::RealmEliminated { realm } => Some(*realm),
            _ => None,
        })
        .collect()
}

/// AAA が P1..P7 を支配し、DDD (P8) は無所属にした帯状マップ。BBB には P5 に部隊を 1 つ残す。
fn eco_after_conquest() -> (World, UnitId) {
    let mut w = eco(r#""victory_land_ratio": 1"#, None);
    for prov in 4..=7 {
        set_controller(&mut w, prov, AAA);
    }
    w.provinces[8].controller = None;
    let u = spawn(&mut w, BBB, 5);
    (w, u)
}

#[test]
fn realm_eliminated_is_emitted_once_only_after_both_land_and_units_are_gone() {
    let ddd = RealmId(4);
    let (mut w, u) = eco_after_conquest();
    assert!(w.eliminated_realms().is_empty(), "開始時点では全陣営が陸地を持つ");
    assert!(!w.is_realm_eliminated(BBB), "陸地を失っても部隊が残る間は脱落しない");
    assert!(w.is_realm_eliminated(CCC) && w.is_realm_eliminated(ddd));
    assert!(!w.is_realm_eliminated(RealmId(0)), "無所属は脱落しない");

    let events = steps(&mut w, DAY);
    assert_eq!(eliminated_events(&events), vec![CCC, ddd], "RealmId 昇順に 1 回ずつ");
    assert!(match_events(&events).is_empty(), "部隊の残る BBB がいるので Elimination では決着しない");
    assert_eq!(w.eliminated_realms().iter().copied().collect::<Vec<_>>(), vec![CCC, ddd]);
    assert!(eliminated_events(&steps(&mut w, 2 * DAY)).is_empty(), "2 回目は出さない");

    // 最後の部隊を失うと BBB も脱落し、同じ日の勝敗判定で AAA の Elimination 勝ち (イベントは脱落が先)。
    apply(&mut w, SimCommand::DisbandUnit { unit: u });
    let events = steps(&mut w, DAY);
    let order: Vec<&WorldEvent> = events
        .iter()
        .filter(|e| matches!(e, WorldEvent::RealmEliminated { .. } | WorldEvent::MatchEnded { .. }))
        .collect();
    assert_eq!(
        order,
        vec![
            &WorldEvent::RealmEliminated { realm: BBB },
            &WorldEvent::MatchEnded { winner: Some(AAA), reason: MatchEndReason::Elimination },
        ]
    );
}

#[test]
fn restoring_land_by_dev_command_or_becoming_a_puppet_clears_the_mark_without_an_event() {
    let ddd = RealmId(4);
    let (mut w, _) = eco_after_conquest();
    steps(&mut w, DAY);
    assert!(w.eliminated_realms().contains(&CCC));
    let h = w.state_hash();
    set_controller(&mut w, 7, CCC);
    assert!(!w.is_realm_eliminated(CCC));
    let events = steps(&mut w, DAY);
    assert!(eliminated_events(&events).is_empty());
    assert!(!w.eliminated_realms().contains(&CCC), "印は外れる");
    assert_ne!(w.state_hash(), h);
    // 傀儡になった Realm は陣営ではないので印を外す (宗主の陣営で判定する)。
    set_parent(&mut w, ddd, Some(AAA));
    assert!(!w.is_realm_eliminated(ddd), "宗主 AAA の陣営として判定する");
    // 再び陸地を失えばもう一度だけ出る: P7 は CCC の滅亡で AAA の所有になっているので、`SetParent` の
    // 占領の正規化 (戦争していない陣営どうしの占領を戻す) で AAA の支配に戻り、CCC はまた陸地を失う。
    assert_eq!(w.province_owner(p(7)), AAA);
    assert_eq!(w.province(p(7)).unwrap().controller, Some(AAA));
    assert_eq!(eliminated_events(&steps(&mut w, DAY)), vec![CCC]);
    assert!(!w.eliminated_realms().contains(&ddd));
}

#[test]
fn elimination_mark_is_part_of_state_hash_and_save_and_continues_identically() {
    let (w, _) = eco_after_conquest();
    let mut a = w.clone();
    let mut b = w.clone();
    steps(&mut a, DAY);
    steps(&mut b, DAY);
    b.eliminated_realms.clear();
    assert_ne!(a.state_hash(), b.state_hash(), "印は state_hash の対象");
    let save = a.to_save();
    assert_eq!(save.eliminated_realms, vec![CCC, RealmId(4)]);
    // 印のある状態でセーブし、ロード後も RealmEliminated を出し直さない。
    let events = assert_save_load_trajectory_eq(&w, |_| {}, DAY + 5, 3 * DAY);
    assert!(eliminated_events(&events).is_empty(), "ロード後に出し直さない");

    use serde_json::Value;
    let bad = |edit: &dyn Fn(&mut Value)| {
        let mut v: Value = serde_json::from_str(&save.to_json_pretty()).unwrap();
        edit(&mut v);
        let s = WorldSave::from_json(&v.to_string()).unwrap();
        let mut target = w.clone();
        let before = target.to_save();
        let r = target.apply_save(&s);
        assert_eq!(target.to_save(), before);
        r
    };
    for list in [serde_json::json!([4, 3]), serde_json::json!([0]), serde_json::json!([3, 3]), serde_json::json!([99])] {
        let r = bad(&|v: &mut Value| v["eliminated_realms"] = list.clone());
        assert!(matches!(r, Err(SaveError::Invalid { .. })), "{list}: {r:?}");
    }
}

#[test]
fn realms_already_eliminated_at_load_are_marked_without_an_event() {
    // DDD の土地 P8 を CCC の州にしたデータ: DDD は開始時点で陸地も部隊もない。
    let mut w = eco("", None);
    w.provinces[8].controller = Some(CCC);
    w.init_stockpiles();
    assert!(w.eliminated_realms().contains(&RealmId(4)));
    assert!(eliminated_events(&steps(&mut w, DAY)).is_empty());
}

// ---- 降伏・滅亡 (陸地をすべて失った陣営の後始末) ----

/// 降伏の後始末を見るための帯状マップ: AAA と CCC が BBB と戦争中で、BBB の P4・P5 を AAA、P6 を CCC が
/// 占領している。BBB は P5 に部隊を 1 つ残している (陸地は無い)。BBB から AAA への講和の提案も保留中。
/// 講和の AI (`peace`) を書いて戦争の開始日を記録させ、停戦 30 日を有効にする (降伏では停戦を作らない)。
fn eco_capitulation(bbb_is_ai: bool) -> (World, UnitId) {
    let scenario = r#"{ "rules": { "unit_speed": 500, "victory_land_ratio": 1, "truce_days": 30 },
        "ai_profiles": { "default": { "declare_war": false, "recruit": false, "peace": {} } } }"#;
    let mut w = World::load_from_dir(write_strip(Some(scenario), None)).unwrap();
    war(&mut w, AAA, BBB);
    war(&mut w, CCC, BBB);
    for prov in [4, 5] {
        set_controller(&mut w, prov, AAA);
    }
    set_controller(&mut w, 6, CCC);
    let u = spawn(&mut w, BBB, 5);
    apply(&mut w, SimCommand::ProposePeace { from: BBB, to: AAA, terms: crate::PeaceTerms::White });
    if bbb_is_ai {
        apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    }
    (w, u)
}

fn capitulation_events(events: &[WorldEvent]) -> Vec<WorldEvent> {
    events
        .iter()
        .filter(|e| {
            matches!(
                e,
                WorldEvent::RealmEliminated { .. }
                    | WorldEvent::ProvinceOwnerChanged { .. }
                    | WorldEvent::StateOwnerChanged { .. }
                    | WorldEvent::UnitDisbanded { .. }
                    | WorldEvent::WarEnded { .. }
            )
        })
        .cloned()
        .collect()
}

#[test]
fn ai_side_without_land_capitulates_even_with_units_and_its_land_goes_to_the_occupiers() {
    use crate::types::ProvinceId;
    let (mut w, u) = eco_capitulation(true);
    assert!(w.war_dates(AAA, BBB).is_some() && w.peace_proposal_between(AAA, BBB).is_some());
    w.ai_orders.insert(u, crate::ai::AiOrder { target: p(4), attack: true, battle: None });
    let ratio = w.side_land_ratio(AAA);
    assert!(!w.is_realm_eliminated(BBB), "部隊が残るので M4a の脱落ではない");

    let events = steps(&mut w, DAY);
    assert_eq!(
        capitulation_events(&events),
        vec![
            WorldEvent::RealmEliminated { realm: BBB },
            WorldEvent::ProvinceOwnerChanged { province: p(4), from: BBB, to: AAA },
            WorldEvent::ProvinceOwnerChanged { province: p(5), from: BBB, to: AAA },
            WorldEvent::ProvinceOwnerChanged { province: p(6), from: BBB, to: CCC },
            WorldEvent::UnitDisbanded { unit: u },
            WorldEvent::WarEnded { a: AAA, b: BBB },
            WorldEvent::WarEnded { a: BBB, b: CCC },
        ],
        "降伏 → 県の移転 (州 ID 昇順) → 部隊の解散 → 戦争の終了 (組の昇順)"
    );
    // 占領していた陣営で分け合う。支配は変わらない (占領のまま残る県は無い)。
    assert_eq!([4, 5, 6].map(|i| w.province_owner(p(i))), [AAA, AAA, CCC]);
    assert_eq!([4, 5, 6].map(|i| controller(&w, i)), [AAA, AAA, CCC]);
    assert_eq!(w.province_owner(ProvinceId(10)), BBB, "陸地でない県は移らない");
    assert_eq!(w.side_land_ratio(AAA), ratio, "支配率 (勝敗の基準) は変わらない");
    // 部隊・AI の目標・戦争・開始日・講和の提案が消え、停戦は作らない。
    assert!(w.unit(u).is_none() && w.ai_orders().is_empty());
    assert!(w.wars.is_empty() && w.all_war_dates().is_empty() && w.peace_proposals().is_empty());
    assert!(w.truces().is_empty());
    assert!(w.is_realm_eliminated(BBB) && w.eliminated_realms().contains(&BBB));
    assert!(w.match_outcome().is_none(), "AAA・CCC・DDD が残る");
    // 翌日以降は何も起きない (1 回だけ)。
    assert!(capitulation_events(&steps(&mut w, 2 * DAY)).is_empty());
}

#[test]
fn player_side_keeps_fighting_while_units_remain_and_falls_with_the_last_unit() {
    let (mut w, u) = eco_capitulation(false);
    let events = steps(&mut w, 2 * DAY);
    assert!(capitulation_events(&events).is_empty(), "部隊が残る間は滅びない");
    assert_eq!([4, 5, 6].map(|i| w.province_owner(p(i))), [BBB; 3], "占領されたまま (奪い返せる)");
    assert_eq!([4, 5, 6].map(|i| controller(&w, i)), [AAA, AAA, CCC]);
    assert_eq!(w.wars.len(), 2);
    assert!(w.peace_proposal_between(AAA, BBB).is_some());

    // 最後の部隊を失った日に滅び、県は占領していた陣営のものになる。
    apply(&mut w, SimCommand::DisbandUnit { unit: u });
    let events = steps(&mut w, DAY);
    assert_eq!(
        capitulation_events(&events),
        vec![
            WorldEvent::RealmEliminated { realm: BBB },
            WorldEvent::ProvinceOwnerChanged { province: p(4), from: BBB, to: AAA },
            WorldEvent::ProvinceOwnerChanged { province: p(5), from: BBB, to: AAA },
            WorldEvent::ProvinceOwnerChanged { province: p(6), from: BBB, to: CCC },
            WorldEvent::WarEnded { a: AAA, b: BBB },
            WorldEvent::WarEnded { a: BBB, b: CCC },
        ]
    );
    assert!(w.wars.is_empty() && w.peace_proposals().is_empty());
}

#[test]
fn puppets_share_the_fate_of_their_capitulating_overlord() {
    // CCC は BBB の傀儡 (陣営 BBB)。陣営の陸地 (P4..P7) をすべて AAA が占領し、傀儡 CCC の部隊が残る。
    let mut w = eco("", None);
    set_parent(&mut w, CCC, Some(BBB));
    war(&mut w, AAA, BBB);
    for prov in 4..=7 {
        set_controller(&mut w, prov, AAA);
    }
    let cu = spawn(&mut w, CCC, 7);
    apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    let events = steps(&mut w, DAY);
    assert_eq!(eliminated_events(&events), vec![BBB], "印と RealmEliminated は最上位陣営だけ");
    assert!(w.unit(cu).is_none(), "傀儡の部隊も解散する");
    assert_eq!([4, 5, 6, 7].map(|i| w.province_owner(p(i))), [AAA; 4], "傀儡の所有地も移る");
    assert_eq!(w.realm(CCC).unwrap().parent, Some(BBB), "宗主関係はそのまま");
    assert!(w.wars.is_empty());
    // ステートの陸地がすべて AAA の上書きになったので、ステートごと AAA の所有に正規化される。
    assert!(w.owner_overrides().is_empty());
}

#[test]
fn capitulation_survives_save_and_load() {
    let (w, _) = eco_capitulation(true);
    // 降伏の前にセーブ → ロード後に降伏する。
    let events = assert_save_load_trajectory_eq(&w, |_| {}, 5, 3 * DAY);
    assert_eq!(eliminated_events(&events), vec![BBB]);
    // 降伏の後にセーブ → ロード後も出し直さない。
    let events = assert_save_load_trajectory_eq(&w, |_| {}, DAY + 5, 3 * DAY);
    assert!(capitulation_events(&events).is_empty());
}

#[test]
fn a_fallen_realms_original_capital_can_be_ceded_later() {
    // `capital_tag` の無い帯状マップで本来の首都を直接置いて確かめる (BBB の首都 P4)。
    let (mut w, _) = eco_capitulation(true);
    w.original_capitals = vec![None, None, Some(p(4)), None, None];
    assert!(w.is_uncedable(p(4)));
    steps(&mut w, DAY);
    assert_eq!(w.province_owner(p(4)), AAA, "滅んだ陣営の首都も占領者へ移る");
    assert!(!w.is_uncedable(p(4)), "帰る陣営が無いので以後の講和で割譲できる");
}
