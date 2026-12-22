//! M6 Step 1 (外交: 防衛同盟・包囲網) の単体テスト。
//!
//! 20x1 の帯状マップ (陸だけ。1 Realm = 1 State):
//!
//! ```text
//! P1-P8 AAA (40%) | P9-P11 BBB (15%) | P12-P14 CCC (15%) | P15-P16 DDD | P17-P18 EEE | P19-P20 FFF (各 10%)
//! ```
//! 横に隣り合う陸の辺コストは 500 (UV 距離 1/20 × 10000)、`unit_speed` 500 で 1 辺 1 tick。
//! 戦闘の損害 0、停戦 30 日。陣営はすべてプレイヤー (AI でない) から始まる。

use crate::cession::PeaceTerms;
use crate::command::SimCommand;
use crate::console_parser::{autocomplete_candidates, parse_console_line, ConsoleAction};
use crate::diplomacy::{alliance_acceptance, AllianceReason, CoalitionLeaveReason};
use crate::fixed::Fixed;
use crate::save::{SaveError, WorldSave, SAVE_FORMAT_VERSION};
use crate::script::{Bindings, Value};
use crate::test_support::{assert_save_load_trajectory_eq, TempDir};
use crate::types::{CommandError, LoadError, ProvinceId, RealmId, UnitId, WorldEvent};
use crate::world::World;

const AAA: RealmId = RealmId(1);
const BBB: RealmId = RealmId(2);
const CCC: RealmId = RealmId(3);
const DDD: RealmId = RealmId(4);
const EEE: RealmId = RealmId(5);
const FFF: RealmId = RealmId(6);
const NONE: RealmId = RealmId(0);

const DAY: u32 = 24;
const TAGS: [&str; 6] = ["AAA", "BBB", "CCC", "DDD", "EEE", "FFF"];
const LAYOUT: &[u8; 20] = b"AAAAAAAABBBCCCDDEEFF";

fn p(id: u16) -> ProvinceId {
    ProvinceId(id)
}

/// 合成マップを書く。`fff_profile` = FFF の `ai_profile` 名。
fn write_map(scenario: &str, fff_profile: Option<&str>) -> TempDir {
    let dir = TempDir::new("gsg_diplomacy_test");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::create_dir_all(dir.join("map")).unwrap();
    let w = |f: &str, t: &str| std::fs::write(dir.join(f), t).unwrap();
    let realms: Vec<String> = TAGS
        .iter()
        .enumerate()
        .map(|(i, tag)| {
            let profile = match (*tag, fff_profile) {
                ("FFF", Some(name)) => format!(r#","ai_profile":"{name}""#),
                _ => String::new(),
            };
            format!(r#"{{"tag":"{tag}","name":"{tag}","color":[{},{},{}]{profile}}}"#, 30 * i + 10, 200 - 30 * i, 7 * i)
        })
        .collect();
    w("data/realms.json", &format!("[{}]", realms.join(",")));
    let states: Vec<String> = TAGS
        .iter()
        .enumerate()
        .map(|(i, tag)| format!(r#"{{"id":{},"name":"S{}","owner":"{tag}","color":[{},{},{}]}}"#, i + 1, i + 1, i + 1, i + 1, i + 1))
        .collect();
    w("data/states.json", &format!("[{}]", states.join(",")));
    let provinces: Vec<String> = LAYOUT
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let id = i + 1;
            let state = usize::from(c - b'A') + 1;
            format!(r#"{{"id":{id},"name":"P{id}","rgb":[{id},{id},{id}],"state_id":{state}}}"#)
        })
        .collect();
    w(
        "data/provinces.json",
        &format!(r#"{{"sea_rgb":[0,0,255],"provinces":[{}]}}"#, provinces.join(",")),
    );
    w("data/scenario.json", scenario);
    let mut img = image::RgbImage::new(20, 1);
    for x in 0..20u8 {
        img.put_pixel(u32::from(x), 0, image::Rgb([x + 1; 3]));
    }
    img.save(dir.join("map/japan_provinces.png")).unwrap();
    dir
}

/// `diplomacy` = `rules.diplomacy` の JSON (`None` で外交なし)、`alliance` = `ai_profiles.default.alliance`、
/// `extra_profiles` = `ai_profiles` に足すプロファイル (`, "name": {...}` の形)。
fn scenario(diplomacy: Option<&str>, alliance: Option<&str>, extra_profiles: &str) -> String {
    let diplomacy = diplomacy.map_or(String::new(), |d| format!(r#", "diplomacy": {d}"#));
    let alliance = alliance.map_or(String::new(), |a| format!(r#", "alliance": {a}"#));
    format!(
        r#"{{ "rules": {{ "unit_speed": 500, "combat_damage_rate": 0, "truce_days": 30{diplomacy} }},
          "ai_profiles": {{ "default": {{ "declare_war": false, "recruit": false{alliance} }}{extra_profiles} }} }}"#
    )
}

fn try_load(scenario: &str, fff_profile: Option<&str>) -> Result<World, LoadError> {
    World::load_from_dir(write_map(scenario, fff_profile))
}

fn load(scenario: &str, fff_profile: Option<&str>) -> World {
    try_load(scenario, fff_profile).unwrap_or_else(|e| panic!("{e}"))
}

/// 外交あり (`diplomacy` = `rules.diplomacy` の JSON)。
fn world(diplomacy: &str) -> World {
    load(&scenario(Some(diplomacy), None, ""), None)
}

fn try_cmd(w: &mut World, cmd: SimCommand) -> Result<Vec<WorldEvent>, CommandError> {
    w.apply_command(cmd).map(|r| r.events)
}

/// `CommandError` は `PartialEq` でないので `Debug` 表現で比べる。
fn assert_err(result: Result<Vec<WorldEvent>, CommandError>, expected: CommandError) {
    let e = result.expect_err("エラーになるはず");
    assert_eq!(format!("{e:?}"), format!("{expected:?}"));
}

fn apply(w: &mut World, cmd: SimCommand) -> Vec<WorldEvent> {
    let text = format!("{cmd:?}");
    w.apply_command(cmd)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .events
}

fn form(w: &mut World, a: RealmId, b: RealmId) -> Vec<WorldEvent> {
    apply(w, SimCommand::FormAlliance { a, b })
}

fn join(w: &mut World, realm: RealmId, target: RealmId) -> Vec<WorldEvent> {
    apply(w, SimCommand::JoinCoalition { realm, target })
}

fn war(w: &mut World, a: RealmId, b: RealmId) -> Vec<WorldEvent> {
    apply(w, SimCommand::DeclareWar { a, b })
}

fn peace(w: &mut World, a: RealmId, b: RealmId) -> Vec<WorldEvent> {
    apply(w, SimCommand::MakePeace { a, b, terms: PeaceTerms::White })
}

fn control(w: &mut World, provinces: std::ops::RangeInclusive<u16>, realm: RealmId) {
    for id in provinces {
        apply(w, SimCommand::SetController { province: p(id), realm });
    }
}

fn spawn(w: &mut World, owner: RealmId, at: u16) -> UnitId {
    apply(w, SimCommand::SpawnUnit { owner, province: p(at), unit_type: None });
    w.units().last().unwrap().id
}

fn loc(w: &World, unit: UnitId) -> ProvinceId {
    w.unit(unit).unwrap().location
}

fn controller(w: &World, id: u16) -> RealmId {
    w.province(p(id)).unwrap().controller.unwrap()
}

fn days(w: &mut World, n: u32) -> Vec<WorldEvent> {
    w.step_n(n * DAY).unwrap()
}

fn today(w: &World) -> u64 {
    w.clock.day_index()
}

/// 外交のイベント (同盟・包囲網) だけ。
fn diplomatic(events: &[WorldEvent]) -> Vec<WorldEvent> {
    events
        .iter()
        .filter(|e| {
            matches!(
                e,
                WorldEvent::AllianceProposed { .. }
                    | WorldEvent::AllianceAnswered { .. }
                    | WorldEvent::AllianceFormed { .. }
                    | WorldEvent::AllianceBroken { .. }
                    | WorldEvent::AllianceCallToArms { .. }
                    | WorldEvent::CoalitionJoined { .. }
                    | WorldEvent::CoalitionLeft { .. }
                    | WorldEvent::CoalitionDissolved { .. }
                    | WorldEvent::CoalitionWarTriggered { .. }
            )
        })
        .cloned()
        .collect()
}

fn diplomacy_is_empty(w: &World) -> bool {
    w.alliances().is_empty()
        && w.alliance_proposals().is_empty()
        && w.alliance_cooldowns().is_empty()
        && w.coalitions().is_empty()
}

fn milli(v: i64) -> Fixed {
    Fixed::from_milli(v)
}

// ---- F1: 同盟の基本 ----

#[test]
fn allies_pass_recover_and_liberate_and_breaking_starts_a_truce() {
    let mut w = world("{}");
    let c = spawn(&mut w, CCC, 12);
    assert!(!w.can_enter(CCC, p(10)));
    assert!(try_cmd(&mut w, SimCommand::MoveUnit { unit: c, to: p(10) }).is_err());

    assert_eq!(form(&mut w, CCC, BBB), vec![WorldEvent::AllianceFormed { a: BBB, b: CCC }]);
    assert!(w.is_allied(BBB, CCC) && w.is_allied(CCC, BBB));
    assert!(w.is_friendly(CCC, BBB) && !w.is_friendly(AAA, BBB));
    assert_eq!(w.allies_of(BBB), vec![CCC]);
    assert_eq!(w.ally_count(BBB), 1);
    // 上限 1・同盟済み・同盟国への宣戦。
    assert_err(
        try_cmd(&mut w, SimCommand::ProposeAlliance { from: DDD, to: BBB }),
        CommandError::AllianceLimitReached { realm: BBB, max: 1 },
    );
    assert_err(
        try_cmd(&mut w, SimCommand::ProposeAlliance { from: BBB, to: CCC }),
        CommandError::AlreadyAllied { a: BBB, b: CCC },
    );
    assert_err(
        try_cmd(&mut w, SimCommand::DeclareWar { a: CCC, b: BBB }),
        CommandError::Allied { a: BBB, b: CCC },
    );

    // 通行: 同盟国の土地へ入れる。支配は変わらない。
    assert!(w.can_enter(CCC, p(10)));
    apply(&mut w, SimCommand::MoveUnit { unit: c, to: p(10) });
    days(&mut w, 1);
    assert_eq!(loc(&w, c), p(10));
    assert_eq!(controller(&w, 10), BBB);
    assert_eq!(controller(&w, 11), BBB);

    // 回復: 同盟国の土地でも回復する。
    apply(&mut w, SimCommand::SetStrength { unit: c, strength: Fixed::from_int(10) });
    days(&mut w, 1);
    assert!(w.unit(c).unwrap().strength > Fixed::from_int(10));

    // 解放: 防衛同盟で参戦した CCC が、AAA に占領された BBB の土地を BBB へ取り返す。
    let ev = war(&mut w, AAA, BBB);
    assert_eq!(
        ev,
        vec![
            WorldEvent::WarDeclared { a: AAA, b: BBB },
            WorldEvent::AllianceCallToArms { ally: CCC, defender: BBB, attacker: AAA },
            WorldEvent::WarDeclared { a: AAA, b: CCC },
        ]
    );
    control(&mut w, 11..=11, AAA);
    apply(&mut w, SimCommand::MoveUnit { unit: c, to: p(11) });
    days(&mut w, 1);
    assert_eq!(loc(&w, c), p(11));
    assert_eq!(controller(&w, 11), BBB, "同盟国の土地は所有国へ戻る");

    // 破棄: 停戦 (break_truce_days = 90) と取り残された部隊の追放。
    let day = today(&w);
    let ev = apply(&mut w, SimCommand::BreakAlliance { a: CCC, b: BBB });
    assert_eq!(
        ev,
        vec![
            WorldEvent::AllianceBroken { a: BBB, b: CCC, by: CCC },
            WorldEvent::UnitExpelled { unit: c, from: p(11), to: p(12) },
        ]
    );
    assert!(!w.is_allied(BBB, CCC) && !w.is_friendly(BBB, CCC));
    assert_eq!(w.truce_until(BBB, CCC), Some(day + 90));
    assert_err(
        try_cmd(&mut w, SimCommand::DeclareWar { a: BBB, b: CCC }),
        CommandError::Truce { a: BBB, b: CCC, until_day: day + 90 },
    );
    assert_err(
        try_cmd(&mut w, SimCommand::BreakAlliance { a: CCC, b: BBB }),
        CommandError::NotAllied { a: BBB, b: CCC },
    );
}

#[test]
fn a_defender_retreats_into_allied_land() {
    let mut w = world("{}");
    form(&mut w, BBB, CCC);
    let c = spawn(&mut w, CCC, 12);
    apply(&mut w, SimCommand::MoveUnit { unit: c, to: p(10) });
    days(&mut w, 1);
    assert_eq!(loc(&w, c), p(10));
    war(&mut w, AAA, BBB);
    assert!(w.at_war(AAA, CCC));
    apply(&mut w, SimCommand::SetStrength { unit: c, strength: Fixed::from_int(1) });
    let a = spawn(&mut w, AAA, 8);
    apply(&mut w, SimCommand::MoveUnit { unit: a, to: p(10) });
    let mut retreated = None;
    for _ in 0..(4 * DAY) {
        let ev = w.step();
        if let Some(e) = ev.iter().find(|e| matches!(e, WorldEvent::UnitRetreated { unit, .. } if *unit == c)) {
            retreated = Some(e.clone());
            break;
        }
        assert!(
            !ev.contains(&WorldEvent::UnitDisbanded { unit: c }),
            "退却先が無いと壊滅する (同盟国の土地へ退却できていない)"
        );
    }
    assert_eq!(retreated, Some(WorldEvent::UnitRetreated { unit: c, from: p(10), to: p(11) }));
    assert_eq!(loc(&w, c), p(11));
}

// ---- F2: 三角同盟 ----

#[test]
fn triangle_alliance_breaks_before_the_call_to_arms() {
    let mut w = world(r#"{ "max_allies": 2 }"#);
    form(&mut w, AAA, CCC);
    form(&mut w, BBB, CCC);
    let ev = war(&mut w, AAA, BBB);
    assert_eq!(
        ev,
        vec![
            WorldEvent::WarDeclared { a: AAA, b: BBB },
            WorldEvent::AllianceBroken { a: AAA, b: CCC, by: CCC },
            WorldEvent::AllianceCallToArms { ally: CCC, defender: BBB, attacker: AAA },
            WorldEvent::WarDeclared { a: AAA, b: CCC },
        ]
    );
    assert!(!w.is_allied(AAA, CCC) && w.is_allied(BBB, CCC));
    assert_eq!(w.truce_until(AAA, CCC), None, "三角同盟の破棄は停戦を作らない");
}

#[test]
fn the_defensive_call_to_arms_breaks_a_truce_and_drops_proposals() {
    let mut w = world("{}");
    war(&mut w, AAA, CCC);
    peace(&mut w, AAA, CCC);
    assert!(w.truce_until(AAA, CCC).is_some());
    assert!(matches!(
        try_cmd(&mut w, SimCommand::DeclareWar { a: AAA, b: CCC }),
        Err(CommandError::Truce { .. })
    ));
    form(&mut w, BBB, CCC);
    // 宣戦する 2 陣営の間の保留中の提案は消える。
    apply(&mut w, SimCommand::ProposeAlliance { from: DDD, to: AAA });
    apply(&mut w, SimCommand::ProposeAlliance { from: EEE, to: FFF });
    let ev = war(&mut w, AAA, BBB);
    assert!(ev.contains(&WorldEvent::AllianceCallToArms { ally: CCC, defender: BBB, attacker: AAA }));
    assert!(w.at_war(AAA, CCC));
    assert_eq!(w.truce_until(AAA, CCC), None, "防衛の参戦は停戦を破り、停戦は消える");
    assert_eq!(w.alliance_proposals().len(), 2, "関係のない提案は残る");
    let ev = war(&mut w, AAA, DDD);
    assert_eq!(ev, vec![WorldEvent::WarDeclared { a: AAA, b: DDD }]);
    assert_eq!(w.alliance_proposals().len(), 1);
    assert!(w.alliance_proposal_between(AAA, DDD).is_none());
}

// ---- F3: 包囲網の自動参戦 ----

fn coalition_world() -> World {
    let mut w = world(r#"{ "max_allies": 2 }"#);
    assert_eq!(join(&mut w, BBB, AAA), vec![WorldEvent::CoalitionJoined { realm: BBB, target: AAA }]);
    join(&mut w, CCC, AAA);
    join(&mut w, DDD, AAA);
    w
}

#[test]
fn coalition_join_checks() {
    let mut w = coalition_world();
    assert_eq!(w.coalition_of(BBB), Some(AAA));
    assert!(w.in_coalition(CCC, AAA) && !w.in_coalition(AAA, CCC));
    assert_eq!(w.coalitions()[&AAA].iter().copied().collect::<Vec<_>>(), vec![BBB, CCC, DDD]);
    assert_err(
        try_cmd(&mut w, SimCommand::JoinCoalition { realm: BBB, target: AAA }),
        CommandError::AlreadyInCoalition { realm: BBB, target: AAA },
    );
    // 標的が閾値未満・自国が閾値以上。
    assert!(matches!(
        try_cmd(&mut w, SimCommand::JoinCoalition { realm: EEE, target: BBB }),
        Err(CommandError::CoalitionIneligible { realm: EEE, target: BBB, .. })
    ));
    assert!(matches!(
        try_cmd(&mut w, SimCommand::JoinCoalition { realm: AAA, target: AAA }),
        Err(CommandError::SameSide { .. })
    ));
    // 標的と同盟・戦争中・停戦中の陣営は加われない。
    form(&mut w, AAA, EEE);
    assert_err(
        try_cmd(&mut w, SimCommand::JoinCoalition { realm: EEE, target: AAA }),
        CommandError::Allied { a: AAA, b: EEE },
    );
    war(&mut w, AAA, FFF);
    assert_err(
        try_cmd(&mut w, SimCommand::JoinCoalition { realm: FFF, target: AAA }),
        CommandError::AlreadyAtWar { a: AAA, b: FFF },
    );
    let ev = peace(&mut w, AAA, FFF);
    assert!(diplomatic(&ev).is_empty());
    assert!(matches!(
        try_cmd(&mut w, SimCommand::JoinCoalition { realm: FFF, target: AAA }),
        Err(CommandError::Truce { .. })
    ));
    // 加盟国と標的の同盟の提案は結べない。
    assert_err(
        try_cmd(&mut w, SimCommand::ProposeAlliance { from: BBB, to: AAA }),
        CommandError::AlreadyInCoalition { realm: BBB, target: AAA },
    );
    // 抜ける。
    assert_eq!(
        apply(&mut w, SimCommand::LeaveCoalition { realm: DDD, target: AAA }),
        vec![WorldEvent::CoalitionLeft { realm: DDD, target: AAA, reason: CoalitionLeaveReason::Voluntary }]
    );
    assert_err(
        try_cmd(&mut w, SimCommand::LeaveCoalition { realm: DDD, target: AAA }),
        CommandError::NotInCoalition { realm: DDD, target: AAA },
    );
}

#[test]
fn offensive_coalition_war_calls_the_other_members_without_chaining() {
    let mut w = coalition_world();
    form(&mut w, AAA, FFF);
    form(&mut w, CCC, EEE);
    // DDD は AAA と停戦中 (攻勢の参戦は停戦を破らない)。
    let day = today(&w);
    w.truces.insert((AAA, DDD), day + 10);
    let ev = war(&mut w, BBB, AAA);
    assert_eq!(
        ev,
        vec![
            WorldEvent::WarDeclared { a: AAA, b: BBB },
            WorldEvent::AllianceCallToArms { ally: FFF, defender: AAA, attacker: BBB },
            WorldEvent::WarDeclared { a: BBB, b: FFF },
            WorldEvent::CoalitionWarTriggered { member: CCC, target: AAA, initiator: BBB, defensive: false },
            WorldEvent::WarDeclared { a: AAA, b: CCC },
        ]
    );
    assert!(!w.at_war(AAA, DDD) && w.truce_until(AAA, DDD).is_some());
    // 連鎖しない: CCC の同盟国 EEE は参戦せず、FFF は CCC と戦争にならない。
    assert!(w.wars().iter().all(|&(a, b)| a != EEE && b != EEE));
    assert!(!w.at_war(FFF, CCC));
    assert!(w.shares_coalition_war(BBB, CCC) && w.is_friendly(BBB, CCC));
    assert!(w.can_enter(CCC, p(9)));
}

#[test]
fn defensive_coalition_war_calls_members_and_breaks_truces() {
    let mut w = coalition_world();
    let day = today(&w);
    w.truces.insert((AAA, DDD), day + 10);
    let ev = war(&mut w, AAA, BBB);
    assert_eq!(
        ev,
        vec![
            WorldEvent::WarDeclared { a: AAA, b: BBB },
            WorldEvent::CoalitionWarTriggered { member: CCC, target: AAA, initiator: AAA, defensive: true },
            WorldEvent::WarDeclared { a: AAA, b: CCC },
            WorldEvent::CoalitionWarTriggered { member: DDD, target: AAA, initiator: AAA, defensive: true },
            WorldEvent::WarDeclared { a: AAA, b: DDD },
        ]
    );
    assert_eq!(w.truce_until(AAA, DDD), None);
    // 標的が加盟国でない陣営に宣戦しても包囲網は動かない。
    let ev = war(&mut w, AAA, EEE);
    assert_eq!(ev, vec![WorldEvent::WarDeclared { a: AAA, b: EEE }]);
}

// ---- F4: 友軍の判定 ----

#[test]
fn coalition_members_are_friendly_only_while_both_fight_the_target() {
    let mut w = coalition_world();
    assert!(!w.is_friendly(BBB, CCC), "標的と戦争していない包囲網の仲間は友軍でない");
    war(&mut w, BBB, AAA);
    assert!(w.shares_coalition_war(BBB, CCC) && w.is_friendly(BBB, CCC));
    war(&mut w, BBB, CCC);
    assert!(w.at_war(BBB, CCC));
    assert!(!w.is_friendly(BBB, CCC), "互いに戦争中なら友軍でない");
    assert!(w.is_friendly(BBB, BBB));
    assert!(!w.is_friendly(NONE, BBB) && !w.is_friendly(BBB, NONE));
}

// ---- F5: 提案・応答・待ち期間 ----

#[test]
fn proposals_answers_cooldowns_and_expiry() {
    let mut w = world(r#"{ "alliance_proposal_days": 2, "reject_cooldown_days": 3 }"#);
    let day0 = today(&w);
    assert_eq!(
        apply(&mut w, SimCommand::ProposeAlliance { from: BBB, to: CCC }),
        vec![WorldEvent::AllianceProposed { from: BBB, to: CCC, expires_day: day0 + 2 }]
    );
    for (from, to) in [(BBB, CCC), (CCC, BBB)] {
        assert_err(
            try_cmd(&mut w, SimCommand::ProposeAlliance { from, to }),
            CommandError::AllianceProposalPending { a: BBB, b: CCC },
    );
    }
    assert_err(
        try_cmd(&mut w, SimCommand::RespondAlliance { from: CCC, to: BBB, accept: true }),
        CommandError::NoAllianceProposal { from: CCC, to: BBB },
    );
    // 条件を満たさなくなった提案の受諾は、エラーにせず取り下げる (待ち期間なし)。
    form(&mut w, BBB, DDD);
    let before = w.clone();
    let ev = apply(&mut w, SimCommand::RespondAlliance { from: BBB, to: CCC, accept: true });
    assert_eq!(
        ev,
        vec![WorldEvent::AllianceAnswered { from: BBB, to: CCC, accepted: false, reason: AllianceReason::Invalidated }]
    );
    assert!(w.alliance_proposals().is_empty() && w.alliance_cooldown_until(BBB, CCC).is_none());
    assert!(!w.is_allied(BBB, CCC));
    assert_ne!(w.state_hash(), before.state_hash());

    // 拒否 → 待ち期間。
    apply(&mut w, SimCommand::ProposeAlliance { from: EEE, to: FFF });
    assert_eq!(
        apply(&mut w, SimCommand::RespondAlliance { from: EEE, to: FFF, accept: false }),
        vec![WorldEvent::AllianceAnswered { from: EEE, to: FFF, accepted: false, reason: AllianceReason::PlayerChoice }]
    );
    assert_eq!(w.alliance_cooldown_until(FFF, EEE), Some(day0 + 3));
    assert_err(
        try_cmd(&mut w, SimCommand::ProposeAlliance { from: FFF, to: EEE }),
        CommandError::AllianceCooldown { a: EEE, b: FFF, until_day: day0 + 3 },
    );

    // 期限切れ → 拒否とみなし、待ち期間。
    apply(&mut w, SimCommand::ProposeAlliance { from: CCC, to: AAA });
    let ev = days(&mut w, 1);
    assert!(diplomatic(&ev).is_empty());
    assert!(w.alliance_proposal_between(AAA, CCC).is_some());
    let ev = days(&mut w, 1);
    assert_eq!(
        diplomatic(&ev),
        vec![WorldEvent::AllianceAnswered { from: CCC, to: AAA, accepted: false, reason: AllianceReason::Expired }]
    );
    assert!(w.alliance_proposals().is_empty());
    assert_eq!(w.alliance_cooldown_until(AAA, CCC), Some(day0 + 2 + 3));

    // 待ち期間は日次処理で明ける。
    assert!(w.alliance_cooldowns().contains_key(&(EEE, FFF)));
    days(&mut w, 1);
    assert!(!w.alliance_cooldowns().contains_key(&(EEE, FFF)));
    assert_eq!(w.alliance_cooldown_until(EEE, FFF), None);
    apply(&mut w, SimCommand::ProposeAlliance { from: FFF, to: EEE });
    assert_eq!(
        apply(&mut w, SimCommand::RespondAlliance { from: FFF, to: EEE, accept: true }),
        vec![
            WorldEvent::AllianceAnswered { from: FFF, to: EEE, accepted: true, reason: AllianceReason::PlayerChoice },
            WorldEvent::AllianceFormed { a: EEE, b: FFF },
        ]
    );
    days(&mut w, 3);
    assert!(w.alliance_cooldowns().is_empty());
}

// ---- F6: 講和と自動終了 ----

#[test]
fn peace_leaves_the_coalition_with_an_event() {
    let mut w = coalition_world();
    war(&mut w, BBB, AAA);
    let ev = peace(&mut w, AAA, BBB);
    assert_eq!(
        diplomatic(&ev),
        vec![WorldEvent::CoalitionLeft { realm: BBB, target: AAA, reason: CoalitionLeaveReason::Peace }]
    );
    assert_eq!(w.coalition_of(BBB), None);
    assert_eq!(w.coalition_of(CCC), Some(AAA));
}

#[test]
fn set_parent_prunes_silently_and_expels() {
    let mut w = coalition_world();
    form(&mut w, DDD, EEE);
    let e = spawn(&mut w, EEE, 17);
    apply(&mut w, SimCommand::MoveUnit { unit: e, to: p(15) });
    days(&mut w, 1);
    assert_eq!(loc(&w, e), p(15));
    let ev = apply(&mut w, SimCommand::SetParent { realm: DDD, parent: Some(FFF) });
    assert!(diplomatic(&ev).is_empty(), "{ev:?}");
    assert!(w.alliances().is_empty());
    assert_eq!(w.coalitions()[&AAA].iter().copied().collect::<Vec<_>>(), vec![BBB, CCC]);
    assert!(ev.contains(&WorldEvent::UnitExpelled { unit: e, from: p(15), to: p(17) }), "{ev:?}");
    // 宗主の変更で包囲網の加盟国が最上位でなくなる。
    let ev = apply(&mut w, SimCommand::SetParent { realm: CCC, parent: Some(BBB) });
    assert!(diplomatic(&ev).is_empty());
    assert_eq!(w.coalitions()[&AAA].iter().copied().collect::<Vec<_>>(), vec![BBB]);
    assert_eq!(w.coalition_of(CCC), Some(AAA), "属国は宗主の包囲網に射影される");
}

#[test]
fn annex_and_capitulation_prune_silently() {
    let mut w = coalition_world();
    form(&mut w, CCC, EEE);
    let ev = apply(&mut w, SimCommand::Annex { target: CCC, by: FFF });
    assert!(diplomatic(&ev).is_empty(), "{ev:?}");
    assert!(w.alliances().is_empty());
    assert_eq!(w.coalitions()[&AAA].iter().copied().collect::<Vec<_>>(), vec![BBB, DDD]);

    // 降伏: DDD (EEE の同盟国) が全土を失う。
    let mut w = world("{}");
    form(&mut w, DDD, EEE);
    war(&mut w, AAA, DDD);
    assert!(w.at_war(AAA, EEE));
    control(&mut w, 15..=16, AAA);
    let ev = days(&mut w, 1);
    assert!(ev.contains(&WorldEvent::RealmEliminated { realm: DDD }), "{ev:?}");
    assert!(diplomatic(&ev).is_empty(), "{ev:?}");
    assert!(w.alliances().is_empty());
}

// ---- F7: 包囲網の日次の維持 ----

#[test]
fn members_that_grow_too_strong_are_disqualified_and_expelled() {
    let mut w = coalition_world();
    war(&mut w, BBB, AAA);
    assert!(w.at_war(AAA, CCC));
    let c = spawn(&mut w, CCC, 12);
    apply(&mut w, SimCommand::MoveUnit { unit: c, to: p(10) });
    days(&mut w, 1);
    assert_eq!(loc(&w, c), p(10));
    // CCC 6/20 = 0.3 (閾値以上)、AAA 5/20 = 0.25 (解散しない)。
    control(&mut w, 1..=3, CCC);
    assert_eq!(w.side_land_ratio(CCC), milli(300));
    let ev = days(&mut w, 1);
    assert_eq!(
        diplomatic(&ev),
        vec![WorldEvent::CoalitionLeft { realm: CCC, target: AAA, reason: CoalitionLeaveReason::Disqualified }]
    );
    let left = ev
        .iter()
        .position(|e| matches!(e, WorldEvent::CoalitionLeft { .. }))
        .unwrap();
    let expelled = ev
        .iter()
        .position(|e| matches!(e, WorldEvent::UnitExpelled { unit, from, .. } if *unit == c && *from == p(10)))
        .unwrap_or_else(|| panic!("{ev:?}"));
    assert!(left < expelled);
    assert!(w.can_enter(CCC, loc(&w, c)));
    assert_eq!(w.coalitions()[&AAA].iter().copied().collect::<Vec<_>>(), vec![BBB, DDD]);
}

#[test]
fn coalitions_dissolve_below_the_dissolve_ratio() {
    let mut w = coalition_world();
    // AAA 4/20 = 0.2 ちょうどは解散しない (「未満」で解散)。
    control(&mut w, 5..=8, FFF);
    assert_eq!(w.side_land_ratio(AAA), milli(200));
    let ev = days(&mut w, 1);
    assert!(diplomatic(&ev).is_empty(), "{ev:?}");
    assert_eq!(w.coalitions()[&AAA].len(), 3);
    control(&mut w, 4..=4, FFF);
    let ev = days(&mut w, 1);
    assert_eq!(diplomatic(&ev), vec![WorldEvent::CoalitionDissolved { target: AAA }]);
    assert!(w.coalitions().is_empty());
}

// ---- F8: 受諾判定・プロファイル・data_hash ----

#[test]
fn acceptance_factors_and_reasons() {
    let w = world("{}");
    let before = w.state_hash();
    // BBB → CCC: AAA (40%) が BBB に隣接 = 共通の脅威 25、隣接 -10。
    let v = alliance_acceptance(&w, BBB, CCC);
    assert!(v.accept);
    assert_eq!(v.reason, AllianceReason::CommonThreat);
    assert_eq!(v.factors.common_threat, Fixed::from_int(25));
    assert_eq!(v.factors.neighbor, Fixed::from_int(-10));
    assert_eq!(v.factors.score, Fixed::from_int(15));
    assert_eq!(v.factors.threshold, Fixed::from_int(10));
    // CCC → DDD: 隣接だけ。
    let v = alliance_acceptance(&w, CCC, DDD);
    assert!(!v.accept);
    assert_eq!(v.reason, AllianceReason::BorderRivalry);
    assert_eq!(v.factors.score, Fixed::from_int(-10));
    // AAA → BBB: 大国 (40% >= 35%) -30、隣接 -10。
    let v = alliance_acceptance(&w, AAA, BBB);
    assert!(!v.accept);
    assert_eq!(v.reason, AllianceReason::StrongPower);
    assert_eq!(v.factors.strong_power, Fixed::from_int(-30));
    assert_eq!(v.factors.score, Fixed::from_int(-40));
    // DDD → FFF: 何もない。
    let v = alliance_acceptance(&w, DDD, FFF);
    assert!(!v.accept);
    assert_eq!(v.reason, AllianceReason::NotInterested);
    assert_eq!(v.factors.score, Fixed::ZERO);
    assert_eq!(w.state_hash(), before, "判定は状態を変えない");

    // 共通の敵。
    let mut x = w.clone();
    war(&mut x, AAA, DDD);
    war(&mut x, AAA, FFF);
    let v = alliance_acceptance(&x, DDD, FFF);
    assert!(v.accept);
    assert_eq!(v.reason, AllianceReason::SharedEnemy);
    assert_eq!(v.factors.shared_enemy, Fixed::from_int(40));

    // 既存の同盟国 (上限 2)。
    let mut x = world(r#"{ "max_allies": 2 }"#);
    form(&mut x, EEE, FFF);
    let v = alliance_acceptance(&x, DDD, EEE);
    assert!(!v.accept);
    assert_eq!(v.reason, AllianceReason::HasAllies);
    assert_eq!(v.factors.existing_allies, Fixed::from_int(-15));
    assert_eq!(v.factors.score, Fixed::from_int(-25));
}

#[test]
fn acceptance_structural_reasons() {
    let base = world("{}");
    let reason = |w: &World, a, b| alliance_acceptance(w, a, b).reason;
    let none = load(&scenario(None, None, ""), None);
    assert_eq!(reason(&none, BBB, CCC), AllianceReason::DiplomacyDisabled);
    assert_eq!(reason(&base, BBB, BBB), AllianceReason::InvalidTarget);
    assert_eq!(reason(&base, NONE, BBB), AllianceReason::InvalidTarget);
    assert_eq!(reason(&base, BBB, RealmId(99)), AllianceReason::InvalidTarget);

    let mut w = base.clone();
    war(&mut w, BBB, CCC);
    assert_eq!(reason(&w, BBB, CCC), AllianceReason::AtWar);
    peace(&mut w, BBB, CCC);
    assert_eq!(reason(&w, BBB, CCC), AllianceReason::Truce);

    let mut w = base.clone();
    form(&mut w, BBB, CCC);
    assert_eq!(reason(&w, BBB, CCC), AllianceReason::AlreadyAllied);
    assert_eq!(reason(&w, DDD, BBB), AllianceReason::MaxAllies);

    let mut w = base.clone();
    apply(&mut w, SimCommand::ProposeAlliance { from: BBB, to: CCC });
    apply(&mut w, SimCommand::RespondAlliance { from: BBB, to: CCC, accept: false });
    assert_eq!(reason(&w, CCC, BBB), AllianceReason::Cooldown);

    let mut w = base.clone();
    join(&mut w, BBB, AAA);
    assert_eq!(reason(&w, AAA, BBB), AllianceReason::HostileCoalition);
}

#[test]
fn ai_targets_answer_at_once() {
    let mut w = world("{}");
    apply(&mut w, SimCommand::SetRealmAi { realm: CCC, enabled: true });
    apply(&mut w, SimCommand::SetRealmAi { realm: DDD, enabled: true });
    assert_eq!(
        apply(&mut w, SimCommand::ProposeAlliance { from: BBB, to: CCC }),
        vec![
            WorldEvent::AllianceAnswered { from: BBB, to: CCC, accepted: true, reason: AllianceReason::CommonThreat },
            WorldEvent::AllianceFormed { a: BBB, b: CCC },
        ]
    );
    let day = today(&w);
    assert_eq!(
        apply(&mut w, SimCommand::ProposeAlliance { from: EEE, to: DDD }),
        vec![WorldEvent::AllianceAnswered { from: EEE, to: DDD, accepted: false, reason: AllianceReason::BorderRivalry }]
    );
    assert_eq!(w.alliance_cooldown_until(DDD, EEE), Some(day + 180));
    assert!(w.alliance_proposals().is_empty());
}

#[test]
fn alliance_profiles_overlay_in_order() {
    let s = scenario(
        Some("{}"),
        Some(r#"{ "threshold": 0 }"#),
        r#", "friendly": { "alliance": { "threshold": -100, "neighbor": 5 } }"#,
    );
    let w = load(&s, Some("friendly"));
    let d = w.ai_profile(DDD).alliance;
    assert_eq!(d.threshold, Fixed::ZERO);
    assert_eq!(d.neighbor, Fixed::from_int(-10));
    assert_eq!(d.shared_enemy, Fixed::from_int(40));
    assert!(!d.propose);
    let f = w.ai_profile(FFF).alliance;
    assert_eq!(f.threshold, Fixed::from_int(-100));
    assert_eq!(f.neighbor, Fixed::from_int(5));
    assert_eq!(f.per_ally, Fixed::from_int(15));
    // 既定 (閾値 0): 隣接 -10 で拒否。
    let v = alliance_acceptance(&w, CCC, DDD);
    assert!(!v.accept, "{v:?}");
    assert_eq!(v.reason, AllianceReason::BorderRivalry);
    // 閾値を下げた陣営は理由が無くても受ける (Willing)。
    let v = alliance_acceptance(&w, DDD, FFF);
    assert!(v.accept, "{v:?}");
    assert_eq!(v.reason, AllianceReason::Willing);
    let v = alliance_acceptance(&w, EEE, FFF);
    assert_eq!(v.reason, AllianceReason::Neighbor);
}

#[test]
fn diplomacy_settings_feed_data_hash_only_when_present() {
    let hash = |s: &str| load(s, None).data_hash();
    let none = hash(&scenario(None, None, ""));
    let default = hash(&scenario(Some("{}"), None, ""));
    assert_ne!(none, default);
    let explicit = hash(&scenario(
        Some(
            r#"{ "max_allies": 1, "break_truce_days": 90, "alliance_proposal_days": 30,
                 "reject_cooldown_days": 180, "coalition_threshold": 0.3, "coalition_dissolve_ratio": 0.2 }"#,
        ),
        None,
        "",
    ));
    assert_eq!(default, explicit, "既定値を書いても同じ");
    assert_ne!(default, hash(&scenario(Some(r#"{ "max_allies": 2 }"#), None, "")));
    assert_ne!(default, hash(&scenario(Some(r#"{ "coalition_threshold": 0.31 }"#), None, "")));
    // AI プロファイルの alliance も、あるときだけ。
    let with_alliance = hash(&scenario(Some("{}"), Some("{}"), ""));
    assert_ne!(default, with_alliance);
    assert_ne!(with_alliance, hash(&scenario(Some("{}"), Some(r#"{ "threshold": 11 }"#), "")));
    assert_ne!(with_alliance, hash(&scenario(Some("{}"), Some(r#"{ "propose": true }"#), "")));
    // 外交の無いシナリオの state_hash は外交の状態に影響されない (空)。
    let w = load(&scenario(None, None, ""), None);
    assert!(diplomacy_is_empty(&w) && w.diplomacy_rules().is_none());
}

#[test]
fn invalid_diplomacy_settings_are_rejected() {
    let bad_rules = [
        r#"{ "max_allies": 17 }"#,
        r#"{ "break_truce_days": 0 }"#,
        r#"{ "alliance_proposal_days": 0 }"#,
        r#"{ "coalition_threshold": 0 }"#,
        r#"{ "coalition_threshold": 1.001 }"#,
        r#"{ "coalition_dissolve_ratio": 0.3 }"#,
        r#"{ "coalition_dissolve_ratio": -0.1 }"#,
        r#"{ "unknown": 1 }"#,
    ];
    for d in bad_rules {
        assert!(try_load(&scenario(Some(d), None, ""), None).is_err(), "{d}");
    }
    assert!(try_load(&scenario(Some(r#"{ "max_allies": 0, "reject_cooldown_days": 0 }"#), None, ""), None).is_ok());
    let bad_profiles = [
        r#"{ "threat_ratio": 0 }"#,
        r#"{ "strong_ratio": 1.5 }"#,
        r#"{ "neighbor": 101 }"#,
        r#"{ "threshold": -101 }"#,
        r#"{ "shared_enemy": -1 }"#,
        r#"{ "per_ally": 101 }"#,
        r#"{ "unknown": 1 }"#,
    ];
    for a in bad_profiles {
        assert!(try_load(&scenario(Some("{}"), Some(a), ""), None).is_err(), "{a}");
    }
}

#[test]
fn every_diplomacy_command_needs_rules_diplomacy() {
    let mut w = load(&scenario(None, None, ""), None);
    let cmds = [
        SimCommand::FormAlliance { a: BBB, b: CCC },
        SimCommand::ProposeAlliance { from: BBB, to: CCC },
        SimCommand::RespondAlliance { from: BBB, to: CCC, accept: true },
        SimCommand::BreakAlliance { a: BBB, b: CCC },
        SimCommand::JoinCoalition { realm: BBB, target: AAA },
        SimCommand::LeaveCoalition { realm: BBB, target: AAA },
    ];
    let before = w.state_hash();
    for cmd in cmds {
        assert_err(try_cmd(&mut w, cmd), CommandError::DiplomacyDisabled);
    }
    assert_eq!(w.state_hash(), before);
    // 宣戦は従来どおり (自動参戦なし)。
    assert_eq!(war(&mut w, AAA, BBB), vec![WorldEvent::WarDeclared { a: AAA, b: BBB }]);
}

#[test]
fn failed_commands_leave_the_world_unchanged() {
    let mut w = coalition_world();
    form(&mut w, EEE, FFF);
    let before = w.state_hash();
    let cmds = [
        SimCommand::FormAlliance { a: EEE, b: FFF },
        SimCommand::FormAlliance { a: BBB, b: BBB },
        SimCommand::ProposeAlliance { from: BBB, to: AAA },
        SimCommand::RespondAlliance { from: CCC, to: DDD, accept: true },
        SimCommand::BreakAlliance { a: BBB, b: CCC },
        SimCommand::JoinCoalition { realm: BBB, target: AAA },
        SimCommand::LeaveCoalition { realm: EEE, target: AAA },
        SimCommand::DeclareWar { a: EEE, b: FFF },
    ];
    for cmd in cmds {
        let text = format!("{cmd:?}");
        assert!(try_cmd(&mut w, cmd).is_err(), "{text}");
        assert_eq!(w.state_hash(), before, "{text}");
    }
}

#[test]
fn form_alliance_removes_mutual_coalition_membership() {
    let mut w = coalition_world();
    let ev = form(&mut w, AAA, BBB);
    assert_eq!(ev, vec![WorldEvent::AllianceFormed { a: AAA, b: BBB }]);
    assert_eq!(w.coalitions()[&AAA].iter().copied().collect::<Vec<_>>(), vec![CCC, DDD]);
}

// ---- F9: セーブ ----

fn save_world() -> World {
    world(r#"{ "alliance_proposal_days": 2, "reject_cooldown_days": 3, "max_allies": 2 }"#)
}

fn save_setup(w: &mut World) {
    form(w, BBB, CCC);
    apply(w, SimCommand::ProposeAlliance { from: DDD, to: EEE });
    apply(w, SimCommand::ProposeAlliance { from: FFF, to: CCC });
    apply(w, SimCommand::RespondAlliance { from: FFF, to: CCC, accept: false });
    join(w, BBB, AAA);
    join(w, DDD, AAA);
    war(w, BBB, AAA);
}

#[test]
fn diplomacy_state_survives_save_load() {
    let base = save_world();
    let events = assert_save_load_trajectory_eq(&base, save_setup, 30, 4 * u64::from(DAY));
    assert!(events.iter().any(|e| matches!(e, WorldEvent::AllianceAnswered { reason: AllianceReason::Expired, .. })));

    let mut w = base.clone();
    save_setup(&mut w);
    assert!(w.at_war(AAA, DDD), "攻勢の包囲網で DDD も参戦している");
    let save = w.to_save();
    assert_eq!(save.save_format_version, SAVE_FORMAT_VERSION);
    assert_eq!(SAVE_FORMAT_VERSION, 11);
    let text = save.to_json_pretty();
    for key in ["\"alliances\"", "\"alliance_proposals\"", "\"alliance_cooldowns\"", "\"coalitions\""] {
        assert!(text.contains(key), "{key}: {text}");
    }
    let edit = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        f(&mut v);
        base.clone().apply_save(&WorldSave::from_json(&v.to_string()).unwrap())
    };
    assert!(edit(&|_| {}).is_ok());
    let invalid: [&dyn Fn(&mut serde_json::Value); 9] = [
        // v9 のセーブに外交の状態があるのは不正。
        &|v| v["save_format_version"] = 9.into(),
        // 同盟: 逆順・自分自身・戦争中の組・重複。
        &|v| v["alliances"] = serde_json::json!([{ "a": 3, "b": 2 }]),
        &|v| v["alliances"] = serde_json::json!([{ "a": 2, "b": 2 }]),
        &|v| v["alliances"] = serde_json::json!([{ "a": 1, "b": 2 }]),
        &|v| v["alliances"] = serde_json::json!([{ "a": 2, "b": 3 }, { "a": 2, "b": 3 }]),
        // 提案: 期限切れ。
        &|v| v["alliance_proposals"][0]["expires_day"] = 0.into(),
        // 待ち期間: 明けている。
        &|v| v["alliance_cooldowns"][0]["until_day"] = 0.into(),
        // 包囲網: 加盟国が空・2 つの包囲網に加盟。
        &|v| v["coalitions"][0]["members"] = serde_json::json!([]),
        &|v| v["coalitions"] = serde_json::json!([
            { "target": 1, "members": [2, 4] },
            { "target": 3, "members": [4] }
        ]),
    ];
    for (i, f) in invalid.iter().enumerate() {
        let err = edit(*f).unwrap_err();
        assert!(matches!(err, SaveError::Invalid { .. }), "{i}: {err}");
    }
}

#[test]
fn v9_saves_load_without_diplomacy_state() {
    let w = save_world();
    let mut v: serde_json::Value = serde_json::from_str(&w.to_save().to_json_pretty()).unwrap();
    for key in ["alliances", "alliance_proposals", "alliance_cooldowns", "coalitions"] {
        assert!(v.get(key).is_none(), "空の外交の状態は書かない: {key}");
    }
    v["save_format_version"] = 9.into();
    let mut loaded = w.clone();
    save_setup(&mut loaded);
    loaded.apply_save(&WorldSave::from_json(&v.to_string()).unwrap()).unwrap();
    assert_eq!(loaded.state_hash(), w.state_hash());
    assert!(diplomacy_is_empty(&loaded));
}

#[test]
fn a_cooldown_between_sides_at_war_survives_save_load() {
    let base = save_world();
    let setup = |w: &mut World| {
        apply(w, SimCommand::ProposeAlliance { from: CCC, to: DDD });
        apply(w, SimCommand::RespondAlliance { from: CCC, to: DDD, accept: false });
        war(w, CCC, DDD);
    };
    assert_save_load_trajectory_eq(&base, setup, 5, 4 * u64::from(DAY));
}

// ---- F10: 式とコンソール ----

#[test]
fn expressions_read_alliances_and_coalitions() {
    let mut w = world("{}");
    form(&mut w, BBB, CCC);
    join(&mut w, DDD, AAA);
    let eval = |w: &World, src: &str| w.eval_expr(src, Bindings::default()).unwrap();
    assert_eq!(eval(&w, "allied_with(@BBB, @CCC)"), Value::Bool(true));
    assert_eq!(eval(&w, "allied_with(@CCC, @BBB)"), Value::Bool(true));
    assert_eq!(eval(&w, "allied_with(@AAA, @BBB)"), Value::Bool(false));
    assert_eq!(eval(&w, "allied_with(@BBB, @BBB)"), Value::Bool(false));
    assert_eq!(eval(&w, "in_coalition(@DDD, @AAA)"), Value::Bool(true));
    assert_eq!(eval(&w, "in_coalition(@AAA, @DDD)"), Value::Bool(false));
    assert_eq!(eval(&w, "@BBB.ally_count"), Value::Fixed(Fixed::from_int(1)));
    assert_eq!(eval(&w, "@AAA.ally_count"), Value::Fixed(Fixed::ZERO));
    assert_eq!(eval(&w, "@DDD.coalition_target"), Value::Realm(AAA));
    assert_eq!(eval(&w, "@BBB.coalition_target"), Value::Realm(NONE));
    // 無所属 (ID 0) は偽。
    assert_eq!(eval(&w, "allied_with(@BBB.coalition_target, @BBB)"), Value::Bool(false));
    assert_eq!(eval(&w, "in_coalition(@BBB.coalition_target, @AAA)"), Value::Bool(false));
    // 属国は最上位に射影する (ally_count だけは属国で 0)。
    apply(&mut w, SimCommand::SetParent { realm: EEE, parent: Some(BBB) });
    assert_eq!(eval(&w, "allied_with(@EEE, @CCC)"), Value::Bool(true));
    assert_eq!(eval(&w, "@EEE.ally_count"), Value::Fixed(Fixed::ZERO));
    apply(&mut w, SimCommand::SetParent { realm: FFF, parent: Some(DDD) });
    assert_eq!(eval(&w, "in_coalition(@FFF, @AAA)"), Value::Bool(true));
    assert_eq!(eval(&w, "@FFF.coalition_target"), Value::Realm(AAA));
    // 式の型の誤り。
    assert!(w.eval_expr("allied_with(@BBB)", Bindings::default()).is_err());
    assert!(w.eval_expr("in_coalition(@BBB, 1)", Bindings::default()).is_err());
}

#[test]
fn console_diplomacy_commands() {
    let w = world("{}");
    let parse = |line: &str| parse_console_line(&w, line);
    let sim = ConsoleAction::Sim;
    assert_eq!(parse("ally BBB CCC").unwrap(), sim(SimCommand::FormAlliance { a: BBB, b: CCC }));
    assert_eq!(parse("form_alliance bbb ccc").unwrap(), sim(SimCommand::FormAlliance { a: BBB, b: CCC }));
    assert_eq!(parse("propose_ally BBB CCC").unwrap(), sim(SimCommand::ProposeAlliance { from: BBB, to: CCC }));
    assert_eq!(
        parse("respond_ally BBB CCC yes").unwrap(),
        sim(SimCommand::RespondAlliance { from: BBB, to: CCC, accept: true })
    );
    assert_eq!(
        parse("respond_ally BBB CCC n").unwrap(),
        sim(SimCommand::RespondAlliance { from: BBB, to: CCC, accept: false })
    );
    assert!(parse("respond_ally BBB CCC").is_err());
    assert!(parse("respond_ally BBB CCC maybe").is_err());
    assert_eq!(parse("unally BBB CCC").unwrap(), sim(SimCommand::BreakAlliance { a: BBB, b: CCC }));
    assert_eq!(parse("coalition BBB AAA").unwrap(), sim(SimCommand::JoinCoalition { realm: BBB, target: AAA }));
    assert_eq!(
        parse("leave_coalition BBB AAA").unwrap(),
        sim(SimCommand::LeaveCoalition { realm: BBB, target: AAA })
    );
    assert!(parse("ally BBB").is_err());
    assert!(parse("ally BBB XXX").is_err());
    assert!(parse("coalition BBB AAA CCC").is_err());

    assert_eq!(autocomplete_candidates(&w, "ally b"), vec!["ally BBB"]);
    assert_eq!(autocomplete_candidates(&w, "unally BBB c"), vec!["unally BBB CCC"]);
    assert_eq!(autocomplete_candidates(&w, "coalition BBB a"), vec!["coalition BBB AAA"]);
    assert_eq!(autocomplete_candidates(&w, "propose_ally d"), vec!["propose_ally DDD"]);
    assert_eq!(
        autocomplete_candidates(&w, "respond_ally BBB CCC "),
        vec!["respond_ally BBB CCC no", "respond_ally BBB CCC yes"]
    );
}

// ---- F11: 同梱シナリオ・再読み込み ----

#[test]
fn bundled_scenarios_have_no_diplomacy_state() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    for dir in [
        root.clone(),
        root.join("prototype"),
        root.join("examples/fictional_continent"),
        root.join("japan_regions"),
    ] {
        let mut w = World::load_from_dir(&dir).unwrap();
        assert!(diplomacy_is_empty(&w), "{}", dir.display());
        w.step_n(2 * DAY).unwrap();
        assert!(diplomacy_is_empty(&w), "{}", dir.display());
    }
}

#[test]
fn reload_resets_the_diplomacy_state() {
    let dir = write_map(&scenario(Some("{}"), None, ""), None);
    let mut w = World::load_from_dir(&dir).unwrap();
    let fresh = w.state_hash();
    form(&mut w, BBB, CCC);
    join(&mut w, DDD, AAA);
    apply(&mut w, SimCommand::ProposeAlliance { from: EEE, to: FFF });
    assert!(!diplomacy_is_empty(&w));
    w.reload_from_dir(&dir).unwrap();
    assert!(diplomacy_is_empty(&w));
    assert_eq!(w.state_hash(), fresh);
}

// ---- M6 Step 1 レビュー修正の回帰テスト ----

#[test]
fn mid_day_eliminated_diplomacy_state_survives_save_load_until_daily_mark() {
    let mut w = save_world();
    form(&mut w, BBB, CCC);
    apply(&mut w, SimCommand::ProposeAlliance { from: DDD, to: EEE });
    join(&mut w, DDD, AAA);
    // 日次処理が走る前に CCC の全陸地を剥奪する (部隊もゼロ → 計算上は脱落だが印はまだ無い)。
    control(&mut w, 12..=14, AAA);
    assert!(w.is_realm_eliminated(CCC));
    assert!(!w.eliminated_realms.contains(&CCC));
    let save = w.to_save();
    let hash = w.state_hash();
    let mut restored = save_world();
    restored.apply_save(&save).expect("日次処理前の自己生成セーブは読める");
    assert_eq!(restored.state_hash(), hash);
    // 日次処理で印が付いた後のセーブへ CCC の同盟を差し込むと拒否される。
    days(&mut w, 1);
    assert!(w.eliminated_realms.contains(&CCC));
    assert!(w.alliances().is_empty());
    let mut v: serde_json::Value = serde_json::from_str(&w.to_save().to_json_pretty()).unwrap();
    v["alliances"] = serde_json::json!([{ "a": 2, "b": 3 }]);
    let bad = WorldSave::from_json(&v.to_string()).unwrap();
    assert!(matches!(save_world().apply_save(&bad), Err(SaveError::Invalid { .. })));
}

#[test]
fn last_member_leaving_or_making_peace_dissolves_the_coalition() {
    let mut w = world("{}");
    join(&mut w, BBB, AAA);
    assert_eq!(
        apply(&mut w, SimCommand::LeaveCoalition { realm: BBB, target: AAA }),
        vec![
            WorldEvent::CoalitionLeft { realm: BBB, target: AAA, reason: CoalitionLeaveReason::Voluntary },
            WorldEvent::CoalitionDissolved { target: AAA },
        ]
    );
    assert!(w.coalitions().is_empty());

    let mut w2 = world("{}");
    join(&mut w2, BBB, AAA);
    war(&mut w2, BBB, AAA);
    let ev = peace(&mut w2, AAA, BBB);
    assert_eq!(
        diplomatic(&ev),
        vec![
            WorldEvent::CoalitionLeft { realm: BBB, target: AAA, reason: CoalitionLeaveReason::Peace },
            WorldEvent::CoalitionDissolved { target: AAA },
        ]
    );
    assert!(w2.coalitions().is_empty());
}

#[test]
fn offensive_coalition_excludes_war_with_initiator_and_truce_with_target() {
    let mut w = world("{}");
    join(&mut w, BBB, AAA);
    join(&mut w, CCC, AAA);
    join(&mut w, EEE, AAA);
    // CCC は発起人 BBB と交戦中。
    war(&mut w, BBB, CCC);
    war(&mut w, BBB, AAA);
    assert!(!w.at_war(CCC, AAA), "発起人 BBB と交戦中の CCC は攻勢参戦しない");
    assert!(w.at_war(EEE, AAA), "条件を満たす EEE は標的 AAA へ攻勢参戦する");
}

#[test]
fn offensive_coalition_respects_truce_with_target() {
    let mut w = world("{}");
    war(&mut w, CCC, AAA);
    peace(&mut w, CCC, AAA);
    assert!(w.truce_until(CCC, AAA).is_some());
    // 停戦を強制注入して (JoinCoalition は停戦中を弾くため) 攻勢トリガーの停戦除外を確認する。
    join(&mut w, BBB, AAA);
    w.coalitions.entry(AAA).or_default().insert(CCC);
    war(&mut w, BBB, AAA);
    assert!(w.at_war(BBB, AAA));
    assert!(!w.at_war(CCC, AAA), "標的と停戦中の加盟国は攻勢参戦しない");
    assert!(w.truce_until(CCC, AAA).is_some());
}

#[test]
fn form_alliance_expels_units_stranded_after_leaving_coalition() {
    let mut w = world("{}");
    join(&mut w, BBB, AAA);
    join(&mut w, CCC, AAA);
    // BBB の部隊を CCC 領 p(12) へ置く (戦時通行で入った状態を模擬し、AAA とは開戦せず FormAlliance する)。
    let b = spawn(&mut w, BBB, 12);
    assert_eq!(loc(&w, b), p(12));
    // AAA と BBB が開発用 FormAlliance すると BBB は AAA 包囲網から外れ、CCC 領の通行権を失って追放される。
    let ev = form(&mut w, AAA, BBB);
    assert!(ev.iter().any(|e| matches!(e, WorldEvent::AllianceFormed { a, b } if (*a, *b) == (AAA, BBB))));
    assert!(ev.iter().any(|e| matches!(e, WorldEvent::UnitExpelled { unit, from, .. } if *unit == b && *from == p(12))));
    assert_ne!(controller(&w, loc(&w, b).0), CCC);
}

#[test]
fn ai_skips_allies_and_coalition_mates_and_retargets_after_friendly_liberation() {
    // 1. 同盟国・同一包囲網の仲間には宣戦しない。
    let sc = r#"{ "rules": { "unit_speed": 10, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": {} },
      "ai_profiles": { "default": { "declare_war": true, "recruit": false, "war_margin": 1 } } }"#;
    let mut w = load(sc, None);
    let _b = spawn(&mut w, BBB, 9);
    // AAA は強くし、CCC は無防備 (弱小) にして、通常なら BBB が CCC を攻める状況にする。
    for _ in 0..3 {
        spawn(&mut w, AAA, 1);
    }
    form(&mut w, BBB, CCC);
    apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    days(&mut w, 1);
    assert!(!w.at_war(BBB, CCC), "AI は同盟国に宣戦しない");

    let mut w2 = load(sc, None);
    spawn(&mut w2, BBB, 9);
    for _ in 0..3 {
        spawn(&mut w2, AAA, 1);
    }
    join(&mut w2, BBB, AAA);
    join(&mut w2, CCC, AAA);
    apply(&mut w2, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    days(&mut w2, 1);
    assert!(!w2.at_war(BBB, CCC), "AI は同一包囲網の仲間に宣戦しない");

    // 2. 友軍が土地を解放したら、AI は攻撃目標を再判断して移動先を変える。
    let sc_no_war = r#"{ "rules": { "unit_speed": 10, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": {} },
      "ai_profiles": { "default": { "declare_war": false, "recruit": false } } }"#;
    let mut w3 = load(sc_no_war, None);
    form(&mut w3, BBB, CCC);
    war(&mut w3, AAA, CCC);
    assert!(w3.at_war(BBB, AAA), "防衛同盟で BBB も参戦する");
    control(&mut w3, 12..=12, AAA);
    let b3 = spawn(&mut w3, BBB, 11);
    spawn(&mut w3, AAA, 8);
    apply(&mut w3, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    days(&mut w3, 1);
    assert_eq!(w3.ai_orders().get(&b3).map(|o| o.target), Some(p(12)));
    assert!(w3.ai_orders().get(&b3).is_some_and(|o| o.attack));
    // CCC が p(12) を取り返す (AAA が支配する隣県は p(8) のみになる)。
    control(&mut w3, 12..=12, CCC);
    days(&mut w3, 1);
    assert_ne!(w3.ai_orders().get(&b3).map(|o| o.target), Some(p(12)), "友軍解放後は目標を替える");
}

#[test]
fn structural_alliance_rejection_reports_target_threshold() {
    let mut w = load(
        &scenario(
            Some("{}"),
            None,
            r#", "picky": { "alliance": { "threshold": 42 } }"#,
        ),
        Some("picky"),
    );
    war(&mut w, EEE, FFF);
    let v = alliance_acceptance(&w, EEE, FFF);
    assert!(!v.accept);
    assert_eq!(v.reason, AllianceReason::AtWar);
    assert_eq!(v.factors.threshold, Fixed::from_int(42));
}

#[test]
fn save_rejects_self_coalition_member_and_diplomacy_when_disabled() {
    let mut w = save_world();
    join(&mut w, BBB, AAA);
    let text = w.to_save().to_json_pretty();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["coalitions"] = serde_json::json!([{ "target": 1, "members": [1] }]);
    let bad = WorldSave::from_json(&v.to_string()).unwrap();
    assert!(matches!(save_world().apply_save(&bad), Err(SaveError::Invalid { .. })));

    let disabled = load(&scenario(None, None, ""), None);
    let mut v2: serde_json::Value = serde_json::from_str(&disabled.to_save().to_json_pretty()).unwrap();
    v2["alliances"] = serde_json::json!([{ "a": 2, "b": 3 }]);
    let bad2 = WorldSave::from_json(&v2.to_string()).unwrap();
    assert!(matches!(disabled.clone().apply_save(&bad2), Err(SaveError::Invalid { .. })));
}

#[test]
fn set_realm_ai_withdraws_pending_alliance_proposals_to_target() {
    let mut w = world("{}");
    apply(&mut w, SimCommand::ProposeAlliance { from: BBB, to: CCC });
    assert_eq!(w.alliance_proposals().len(), 1);
    let ev = apply(&mut w, SimCommand::SetRealmAi { realm: CCC, enabled: true });
    assert!(w.alliance_proposals().is_empty());
    assert!(w.alliance_cooldowns().is_empty());
    assert!(ev.iter().any(|e| matches!(
        e,
        WorldEvent::AllianceAnswered { from, to, accepted: false, reason: AllianceReason::Expired }
            if (*from, *to) == (BBB, CCC)
    )));
}

// ---- M6 Step 2: preview_war_callers・AI 能動外交・抑止力・共同戦線 ----

fn expected_callers_from_events(events: &[WorldEvent]) -> Vec<(RealmId, bool, crate::diplomacy::WarCallKind)> {
    use crate::diplomacy::WarCallKind;
    events
        .iter()
        .filter_map(|e| match *e {
            WorldEvent::AllianceCallToArms { ally, .. } => {
                Some((ally, true, WarCallKind::AllianceDefense))
            }
            WorldEvent::CoalitionWarTriggered {
                member,
                defensive: true,
                ..
            } => Some((member, true, WarCallKind::CoalitionDefense)),
            WorldEvent::CoalitionWarTriggered {
                member,
                defensive: false,
                ..
            } => Some((member, false, WarCallKind::CoalitionOffense)),
            _ => None,
        })
        .collect()
}

fn preview_tuples(w: &World, attacker: RealmId, defender: RealmId) -> Vec<(RealmId, bool, crate::diplomacy::WarCallKind)> {
    w.preview_war_callers(attacker, defender)
        .into_iter()
        .map(|c| (c.realm, c.joins_defender, c.kind))
        .collect()
}

#[test]
fn preview_war_callers_matches_declare_war_events() {
    // 1. 防衛同盟 + 防衛包囲網
    let mut w = world("{}");
    form(&mut w, BBB, CCC);
    join(&mut w, BBB, AAA);
    join(&mut w, DDD, AAA);
    let preview = preview_tuples(&w, AAA, BBB);
    let ev = war(&mut w, AAA, BBB);
    assert_eq!(preview, expected_callers_from_events(&ev));
    assert_eq!(preview.len(), 2);

    // 2. 攻勢包囲網
    let mut w2 = world("{}");
    join(&mut w2, BBB, AAA);
    join(&mut w2, CCC, AAA);
    let preview2 = preview_tuples(&w2, BBB, AAA);
    let ev2 = war(&mut w2, BBB, AAA);
    assert_eq!(preview2, expected_callers_from_events(&ev2));
    assert_eq!(preview2, vec![(CCC, false, crate::diplomacy::WarCallKind::CoalitionOffense)]);

    // 3. 三角同盟 (BBB が AAA と CCC の両方と同盟し、AAA が CCC に宣戦)
    let mut w3 = world(r#"{ "max_allies": 2 }"#);
    form(&mut w3, BBB, AAA);
    form(&mut w3, BBB, CCC);
    let preview3 = preview_tuples(&w3, AAA, CCC);
    let ev3 = war(&mut w3, AAA, CCC);
    assert_eq!(preview3, expected_callers_from_events(&ev3));
    assert_eq!(preview3, vec![(BBB, true, crate::diplomacy::WarCallKind::AllianceDefense)]);
    assert!(!w3.is_allied(AAA, BBB), "三角同盟は宣戦時に破棄される");

    // 4. 外交無効時は空
    let disabled = load(&scenario(None, None, ""), None);
    assert!(disabled.preview_war_callers(AAA, BBB).is_empty());
}

#[test]
fn ai_war_deterrence_and_offensive_coalition_summing_without_double_count() {
    // 1. 抑止力: 弱隣国 CCC の背後に強同盟国 DDD がいれば BBB は CCC に宣戦しない。
    let sc = r#"{ "rules": { "unit_speed": 10, "defender_bonus": 1.0, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": {} },
      "ai_profiles": { "default": { "declare_war": true, "recruit": false, "war_margin": 1.0 } } }"#;
    let mut w = load(sc, None);
    spawn(&mut w, BBB, 9); // 100
    spawn(&mut w, AAA, 1);
    spawn(&mut w, AAA, 2); // AAA = 200 (抑止)
    let c = spawn(&mut w, CCC, 12);
    apply(&mut w, SimCommand::SetStrength { unit: c, strength: Fixed::from_int(50) }); // CCC = 50
    spawn(&mut w, DDD, 15);
    spawn(&mut w, DDD, 16); // DDD = 200
    form(&mut w, CCC, DDD);
    let cmds = crate::ai::decide_daily(&w, BBB);
    assert!(
        !cmds.iter().any(|cm| matches!(cm, SimCommand::DeclareWar { .. })),
        "強同盟国つき隣国・強国には宣戦しない: {cmds:?}"
    );

    // 2. 攻勢包囲網合算 (二重計上なし):
    // required_attack_strength = sqrt(b) * D。defender_bonus = 4.0, AAA = 100 -> required = 200。
    // BBB = 100, CCC = 50 -> 合算 150 < 200 (二重計上なら 100 + 150 = 250 >= 200 になってしまう)。
    let sc2 = r#"{ "rules": { "unit_speed": 10, "defender_bonus": 4.0, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": {} },
      "ai_profiles": { "default": { "declare_war": true, "recruit": false, "war_margin": 1.0 } } }"#;
    let mut w2 = load(sc2, None);
    spawn(&mut w2, AAA, 1); // 100
    spawn(&mut w2, BBB, 9); // 100
    let c2 = spawn(&mut w2, CCC, 12);
    apply(&mut w2, SimCommand::SetStrength { unit: c2, strength: Fixed::from_int(50) }); // 50
    join(&mut w2, BBB, AAA);
    join(&mut w2, CCC, AAA);
    let cmds2 = crate::ai::decide_daily(&w2, BBB);
    assert!(
        !cmds2.iter().any(|cm| matches!(cm, SimCommand::DeclareWar { a, b } if (*a, *b) == (BBB, AAA))),
        "二重計上せず 100 + 50 < 200 なら宣戦しない: {cmds2:?}"
    );

    // CCC = 100 にすれば 100 + 100 >= 200 で宣戦し、トレースの ally_strength == 100。
    apply(&mut w2, SimCommand::SetStrength { unit: c2, strength: Fixed::from_int(100) });
    w2.set_ai_trace(true);
    apply(&mut w2, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    let ev = days(&mut w2, 1);
    assert!(w2.at_war(BBB, AAA), "攻勢包囲網の合算で宣戦する");
    assert!(w2.at_war(CCC, AAA), "CCC も攻勢参戦する");
    assert!(!ev.iter().any(|e| matches!(e, WorldEvent::AiCommandFailed { .. })));
    let trace = w2.take_ai_trace();
    let cand = trace
        .iter()
        .find(|t| t.realm == "BBB")
        .and_then(|t| t.war.as_ref())
        .and_then(|wt| wt.candidates.iter().find(|c| c.target == "AAA"))
        .expect("AAA の宣戦候補トレースがある");
    assert_eq!(cand.ally_strength, Fixed::from_int(100));
    assert!(cand.ok);
}

#[test]
fn ai_monthly_diplomacy_joins_coalition_prefers_ai_and_skips_same_day_war_and_peace_day() {
    // 1. 包囲網参加 + 同日宣戦スキップ (AiCommandFailed == 0) + AI 優先の同盟提案
    let sc = r#"{
        "rules": { "unit_speed": 10, "defender_bonus": 1.0, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": {} },
        "ai_profiles": {
            "default": {
                "declare_war": true,
                "recruit": false,
                "war_margin": 0.5,
                "alliance": {
                    "propose": true,
                    "shared_enemy": 40,
                    "common_threat": 25,
                    "threat_ratio": 0.30,
                    "strong_power": 30,
                    "strong_ratio": 0.50,
                    "neighbor": -10,
                    "per_ally": 15,
                    "threshold": 10
                }
            }
        }
    }"#;
    let mut w = load(sc, None);
    assert!(w.is_month_start());
    spawn(&mut w, BBB, 9);
    spawn(&mut w, BBB, 10); // AAA に勝てる兵力だが同日包囲網加入するので宣戦スキップ
    spawn(&mut w, AAA, 1);
    apply(&mut w, SimCommand::SetRealmAi { realm: EEE, enabled: true }); // EEE だけ AI、CCC/DDD/FFF は人間
    let cmds = crate::ai::decide_daily(&w, BBB);
    assert!(cmds.iter().any(|c| matches!(c, SimCommand::JoinCoalition { realm: BBB, target: AAA })));
    assert!(
        cmds.iter().any(|c| matches!(c, SimCommand::ProposeAlliance { from: BBB, to: EEE })),
        "人間候補 CCC/DDD より AI 候補 EEE を優先する: {cmds:?}"
    );
    assert!(
        !cmds.iter().any(|c| matches!(c, SimCommand::DeclareWar { a: BBB, b: AAA })),
        "同日外交対象 AAA への宣戦はスキップする: {cmds:?}"
    );
    days(&mut w, 30); // 1936-01-31 (次の日次処理が 1936-02-01 月初)
    w.set_ai_trace(true);
    apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    let ev = days(&mut w, 1);
    assert!(w.is_month_start(), "1936-02-01 に到達している");
    assert!(!ev.iter().any(|e| matches!(e, WorldEvent::AiCommandFailed { .. })), "{ev:?}");
    let tr = w.take_ai_trace();
    let dtr = tr.iter().find(|t| t.realm == "BBB").and_then(|t| t.diplomacy.as_ref()).expect("diplomacy トレース");
    assert_eq!(dtr.coalition_joined.as_deref(), Some("AAA"));
    assert_eq!(dtr.alliance_proposed.as_deref(), Some("EEE"));
    assert!(!w.at_war(BBB, AAA), "同日外交対象 AAA には宣戦していない");

    // 2. AI 候補が居なければ人間候補へフォールバック
    let w_human = load(sc, None);
    let cmds_h = crate::ai::decide_daily(&w_human, BBB);
    assert!(
        cmds_h.iter().any(|c| matches!(c, SimCommand::ProposeAlliance { from: BBB, to } if *to != AAA && *to != BBB)),
        "AI 候補が無いときは人間候補へ提案する: {cmds_h:?}"
    );

    // 3. 講和成立日は外交をスキップする
    let sc_peace = r#"{
        "rules": { "unit_speed": 10, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": {} },
        "ai_profiles": {
            "default": {
                "declare_war": false,
                "recruit": false,
                "peace": { "propose": true, "min_days": 0, "threshold": 100 },
                "alliance": { "propose": true, "common_threat": 25, "threat_ratio": 0.30, "threshold": 10 }
            }
        }
    }"#;
    let mut w_p = load(sc_peace, None);
    war(&mut w_p, BBB, CCC);
    apply(&mut w_p, SimCommand::SetRealmAi { realm: CCC, enabled: true });
    let cmds_p = crate::ai::decide_daily(&w_p, BBB);
    assert!(cmds_p.iter().any(|c| matches!(c, SimCommand::ProposePeace { .. })));
    assert!(!cmds_p.iter().any(|c| matches!(c, SimCommand::JoinCoalition { .. } | SimCommand::ProposeAlliance { .. })));
}

#[test]
fn ai_fights_through_friendly_land_stages_there_and_reinforces_ally_battle() {
    let sc = r#"{
        "rules": { "unit_speed": 500, "defender_bonus": 1.0, "combat_damage_rate": 0, "recovery_per_day": 8, "truce_days": 30, "diplomacy": {} },
        "ai_profiles": { "default": { "declare_war": false, "recruit": false, "attack_margin": 1.2 } }
    }"#;
    // 1. 非隣接同盟国 CCC が BBB 領を通って AAA の空き地 p(8) へ進軍する。
    let mut w = load(sc, None);
    form(&mut w, BBB, CCC);
    war(&mut w, AAA, BBB);
    assert!(w.at_war(AAA, CCC));
    let c = spawn(&mut w, CCC, 12);
    let cmds = crate::ai::decide_daily(&w, CCC);
    assert!(
        cmds.iter().any(|cmd| matches!(cmd, SimCommand::MoveUnit { unit, to } if *unit == c && *to == p(8))),
        "非隣接同盟国が友軍領経由で敵県 p(8) へ進軍する: {cmds:?}"
    );

    // 2. 兵力不足時は敵県へ突入せず、隣接する友軍県 p(9) で待機する。
    let mut w2 = load(sc, None);
    form(&mut w2, BBB, CCC);
    war(&mut w2, AAA, BBB);
    spawn(&mut w2, AAA, 8); // 100 -> need = 120
    let c_main = spawn(&mut w2, CCC, 12); // 100
    let c_rest = spawn(&mut w2, CCC, 13);
    apply(&mut w2, SimCommand::SetStrength { unit: c_rest, strength: Fixed::from_int(40) }); // 回復待ちで total = 140 >= 120
    let cmds2 = crate::ai::decide_daily(&w2, CCC);
    assert!(
        cmds2.iter().any(|cmd| matches!(cmd, SimCommand::MoveUnit { unit, to } if *unit == c_main && *to == p(9))),
        "兵力不足の攻撃では友軍県 p(9) を待機先にする: {cmds2:?}"
    );

    // 3. 友軍領 p(9) の防衛戦へ CCC が増援する。
    let mut w3 = load(sc, None);
    form(&mut w3, BBB, CCC);
    war(&mut w3, AAA, BBB);
    let _b = spawn(&mut w3, BBB, 9);
    let a = spawn(&mut w3, AAA, 8);
    apply(&mut w3, SimCommand::MoveUnit { unit: a, to: p(9) });
    for _ in 0..(4 * DAY) {
        w3.step();
        if !w3.battles().is_empty() {
            break;
        }
    }
    assert!(!w3.battles().is_empty(), "p(9) で戦闘が起きている");
    let c3 = spawn(&mut w3, CCC, 12);
    let cmds3 = crate::ai::decide_daily(&w3, CCC);
    assert!(
        cmds3.iter().any(|cmd| matches!(cmd, SimCommand::MoveUnit { unit, to } if *unit == c3 && *to == p(9))),
        "友軍防衛戦 p(9) へ増援する: {cmds3:?}"
    );
}

#[test]
fn diplomacy_disabled_omits_ai_trace_diplomacy_and_ally_strength() {
    let sc = r#"{ "rules": { "unit_speed": 10, "combat_damage_rate": 0, "truce_days": 30 },
      "ai_profiles": { "default": { "declare_war": true, "recruit": false, "war_margin": 1.0 } } }"#;
    let mut w = load(sc, None);
    spawn(&mut w, BBB, 9);
    spawn(&mut w, AAA, 1);
    spawn(&mut w, CCC, 12);
    w.set_ai_trace(true);
    apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    days(&mut w, 1);
    let trace = w.take_ai_trace();
    let entry = trace.iter().find(|t| t.realm == "BBB").expect("BBB のトレース");
    let json = serde_json::to_value(entry).unwrap();
    assert!(json.get("diplomacy").is_none(), "外交無効時は diplomacy キーを出さない: {json}");
    let cands = json["war"]["candidates"].as_array().expect("candidates あり");
    assert!(!cands.is_empty());
    for c in cands {
        assert!(c.get("ally_strength").is_none(), "外交無効時は ally_strength キーを出さない: {c}");
    }
}

// ---- M6 Step 2b: M1〜M3・L1・BreakAlliance ----

#[test]
fn m1_unreachable_ally_and_friend_of_friend_do_not_grant_front() {
    // 1. 非隣接同盟国 DDD が EEE と開戦して BBB も防衛参戦するが、中立 CCC に分断されて到達不能。
    //    BBB の has_front は偽のままで、中立隣国 CCC へ宣戦でき、宣戦しない設定なら中立国境守備を維持する。
    let sc_war = r#"{ "rules": { "unit_speed": 10, "defender_bonus": 1.0, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": {} },
      "ai_profiles": { "default": { "declare_war": true, "recruit": false, "war_margin": 1.0 } } }"#;
    let mut w = load(sc_war, None);
    form(&mut w, BBB, DDD);
    war(&mut w, EEE, DDD);
    assert!(w.at_war(BBB, EEE));
    spawn(&mut w, AAA, 1);
    spawn(&mut w, AAA, 2); // AAA は強くて宣戦対象外
    spawn(&mut w, BBB, 10);
    // CCC は無防備 (strength 0)
    w.set_ai_trace(true);
    apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    days(&mut w, 1);
    assert!(w.at_war(BBB, CCC), "到達不能な戦線しかないため他隣国 CCC へ宣戦できる");
    let tr = w.take_ai_trace();
    let b_entry = tr.iter().find(|t| t.realm == "BBB").expect("BBB のトレース");
    assert!(b_entry.war.is_some(), "has_front 偽で宣戦検討が走っている");

    let sc_peace = r#"{ "rules": { "unit_speed": 10, "defender_bonus": 1.0, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": {} },
      "ai_profiles": { "default": { "declare_war": false, "recruit": false } } }"#;
    let mut w2 = load(sc_peace, None);
    form(&mut w2, BBB, DDD);
    war(&mut w2, EEE, DDD);
    let b2 = spawn(&mut w2, BBB, 10);
    w2.set_ai_trace(true);
    apply(&mut w2, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    let cmds = crate::ai::decide_daily(&w2, BBB);
    assert!(
        cmds.iter().any(|c| matches!(c, SimCommand::MoveUnit { unit, to } if *unit == b2 && (*to == p(9) || *to == p(11)))),
        "has_front 偽のため中立国境 (p(9)/p(11)) を守備する: {cmds:?}"
    );
    days(&mut w2, 1);
    let tr2 = w2.take_ai_trace();
    assert!(!tr2.iter().find(|t| t.realm == "BBB").unwrap().has_front);

    // 2. 「同盟の同盟」は reachable_friends に入らない (AAA-BBB 同盟, BBB-CCC 同盟, 共に DDD と交戦中)。
    let sc_fof = r#"{ "rules": { "unit_speed": 10, "defender_bonus": 1.0, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": { "max_allies": 2 } },
      "ai_profiles": { "default": { "declare_war": false, "recruit": false } } }"#;
    let mut w3 = load(sc_fof, None);
    form(&mut w3, AAA, BBB);
    form(&mut w3, BBB, CCC);
    war(&mut w3, DDD, AAA); // BBB が防衛参戦 (AAA, BBB が DDD と交戦)
    war(&mut w3, DDD, CCC); // CCC も DDD と交戦 (BBB は既に DDD と交戦中なので BBB-CCC 同盟は維持)
    assert!(w3.is_allied(AAA, BBB) && w3.is_allied(BBB, CCC) && !w3.is_allied(AAA, CCC));
    assert!(w3.at_war(AAA, DDD) && w3.at_war(BBB, DDD) && w3.at_war(CCC, DDD));
    assert!(!w3.is_friendly(CCC, AAA), "同盟の同盟は直接の友軍ではない");
    let a3 = spawn(&mut w3, AAA, 1);
    let cmds3 = crate::ai::decide_daily(&w3, AAA);
    assert!(
        !cmds3.iter().any(|c| matches!(c, SimCommand::MoveUnit { unit, to } if *unit == a3 && *to == p(15))),
        "同盟の同盟 CCC 経由で敵県 p(15) を攻撃対象にしない: {cmds3:?}"
    );
    w3.set_ai_trace(true);
    apply(&mut w3, SimCommand::SetRealmAi { realm: AAA, enabled: true });
    days(&mut w3, 1);
    let tr3 = w3.take_ai_trace();
    assert!(
        !tr3.iter().find(|t| t.realm == "AAA").unwrap().has_front,
        "同盟の同盟経由の戦線は has_front に含めない"
    );
}

#[test]
fn m2_joining_coalition_skips_same_day_war_on_existing_members() {
    let sc = r#"{
        "rules": { "unit_speed": 10, "defender_bonus": 1.0, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": {} },
        "ai_profiles": {
            "default": {
                "declare_war": true,
                "recruit": false,
                "war_margin": 0.5,
                "alliance": {
                    "propose": true,
                    "shared_enemy": 40,
                    "common_threat": 25,
                    "threat_ratio": 0.30,
                    "strong_power": 30,
                    "strong_ratio": 0.50,
                    "neighbor": -10,
                    "per_ally": 15,
                    "threshold": 10
                }
            }
        }
    }"#;
    let mut w = load(sc, None);
    assert!(w.is_month_start());
    // BBB は既に AAA 包囲網の加盟国。
    join(&mut w, BBB, AAA);
    spawn(&mut w, CCC, 12);
    spawn(&mut w, CCC, 13); // CCC = 200 (弱小 BBB = 50 に通常なら宣戦)
    let b = spawn(&mut w, BBB, 10);
    apply(&mut w, SimCommand::SetStrength { unit: b, strength: Fixed::from_int(50) });
    for _ in 0..5 {
        spawn(&mut w, DDD, 15); // DDD = 500 (宣戦対象外)
    }
    apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    let cmds = crate::ai::decide_daily(&w, CCC);
    assert!(cmds.iter().any(|c| matches!(c, SimCommand::JoinCoalition { realm: CCC, target: AAA })));
    assert!(
        !cmds.iter().any(|c| matches!(c, SimCommand::DeclareWar { a: CCC, b: BBB })),
        "包囲網加入と同日に既存加盟国 BBB へ宣戦しない: {cmds:?}"
    );
    // Ember 中 8: skip_alliance は標的 AAA のみなので、既存加盟国 BBB への同盟提案は妨げない。
    assert!(
        cmds.iter().any(|c| matches!(c, SimCommand::ProposeAlliance { from: CCC, to: BBB })),
        "skip_alliance に既存加盟国を入れず同盟候補として検討できる: {cmds:?}"
    );
}

#[test]
fn m3_offensive_coalition_excludes_unreachable_members_from_ally_strength() {
    // defender_bonus = 4.0 -> AAA(100) に対する必要兵力は 200。
    // BBB(100) と DDD(100) は共に AAA 包囲網だが、非加盟 CCC に分断されているので ally_strength == 0。
    let sc = r#"{ "rules": { "unit_speed": 10, "defender_bonus": 4.0, "combat_damage_rate": 0, "recovery_per_day": 0, "truce_days": 30, "diplomacy": {} },
      "ai_profiles": { "default": { "declare_war": true, "recruit": false, "war_margin": 1.0 } } }"#;
    let mut w = load(sc, None);
    spawn(&mut w, AAA, 1); // 100
    spawn(&mut w, BBB, 9); // 100
    let c = spawn(&mut w, CCC, 12);
    apply(&mut w, SimCommand::SetStrength { unit: c, strength: Fixed::from_int(60) }); // 必要兵力 120 > BBB(100) で非交戦を維持
    spawn(&mut w, DDD, 15); // 100 (CCC に分断されて到達不能)
    join(&mut w, BBB, AAA);
    join(&mut w, DDD, AAA);
    w.set_ai_trace(true);
    apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    days(&mut w, 1);
    assert!(!w.at_war(BBB, AAA), "到達不能な DDD の兵力を合算せず宣戦しない");
    assert!(!w.at_war(BBB, CCC));
    let tr = w.take_ai_trace();
    let cand = tr
        .iter()
        .find(|t| t.realm == "BBB")
        .and_then(|t| t.war.as_ref())
        .and_then(|wt| wt.candidates.iter().find(|c| c.target == "AAA"))
        .expect("AAA の宣戦候補トレースがある");
    assert_eq!(cand.ally_strength, Fixed::ZERO);
    assert!(!cand.ok);

    // CCC (兵力 60) が包囲網に加入すると BBB-CCC-DDD が連結され、DDD(100) + CCC(60) = 160 が合算される。
    join(&mut w, CCC, AAA);
    w.set_ai_trace(true);
    days(&mut w, 1);
    assert!(w.at_war(BBB, AAA), "連結後は DDD も合算されて宣戦する");
    let tr2 = w.take_ai_trace();
    let cand2 = tr2
        .iter()
        .find(|t| t.realm == "BBB")
        .and_then(|t| t.war.as_ref())
        .and_then(|wt| wt.candidates.iter().find(|c| c.target == "AAA"))
        .expect("AAA の宣戦候補トレースがある");
    assert_eq!(cand2.ally_strength, Fixed::from_int(160));
    assert!(cand2.ok);
}

#[test]
fn l1_ai_does_not_declare_war_on_pending_alliance_proposal_partner() {
    let sc = r#"{ "rules": { "unit_speed": 10, "defender_bonus": 1.0, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": { "alliance_proposal_days": 30 } },
      "ai_profiles": { "default": { "declare_war": true, "recruit": false, "war_margin": 0.5 } } }"#;
    let mut w = load(sc, None);
    spawn(&mut w, BBB, 9);
    spawn(&mut w, BBB, 10); // 200
    let c = spawn(&mut w, CCC, 12);
    apply(&mut w, SimCommand::SetStrength { unit: c, strength: Fixed::from_int(50) });
    for _ in 0..5 {
        spawn(&mut w, AAA, 1); // 500 (宣戦対象外)
    }
    apply(&mut w, SimCommand::ProposeAlliance { from: BBB, to: CCC });
    days(&mut w, 1); // 月初でない日へ進める (skip_war は空)
    assert!(!w.is_month_start());
    assert!(w.alliance_proposal_between(BBB, CCC).is_some());
    let cmds = crate::ai::decide_daily(&w, BBB);
    assert!(
        !cmds.iter().any(|cm| matches!(cm, SimCommand::DeclareWar { a: BBB, b: CCC })),
        "保留中の同盟提案相手 CCC へ翌日以降も宣戦しない: {cmds:?}"
    );
    apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    days(&mut w, 1);
    assert!(!w.at_war(BBB, CCC));
}

#[test]
fn break_alliance_on_month_start_when_no_shared_enemy_or_threat_and_respects_conditions() {
    // 1. 終盤 2 陣営 (共通の敵・脅威なし) で月初に破棄。破棄当日は旧友軍領へ MoveUnit せず
    //    ai_command_failed == 0、90 日停戦明け後に宣戦できる。
    let sc = r#"{
        "rules": { "unit_speed": 10, "defender_bonus": 1.0, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": { "break_truce_days": 90 } },
        "ai_profiles": {
            "default": {
                "declare_war": true,
                "recruit": false,
                "war_margin": 1.0,
                "alliance": { "propose": true, "threat_ratio": 0.30, "threshold": 50 }
            }
        }
    }"#;
    let mut w = load(sc, None);
    // BBB と CCC の 2 陣営だけにまとめる (P1-10 = BBB, P11-20 = CCC)。
    control(&mut w, 1..=10, BBB);
    control(&mut w, 11..=20, CCC);
    form(&mut w, BBB, CCC);
    spawn(&mut w, BBB, 10);
    spawn(&mut w, BBB, 9); // 200
    spawn(&mut w, CCC, 12); // 100
    // 破棄日の判断は BreakAlliance のみで早期 return し、MoveUnit を出さない。
    let cmds = crate::ai::decide_daily(&w, BBB);
    assert_eq!(cmds, vec![SimCommand::BreakAlliance { a: BBB, b: CCC }]);
    days(&mut w, 30); // 1936-01-31 (次の日次処理が 1936-02-01 月初)
    w.set_ai_trace(true);
    apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    let ev = days(&mut w, 1);
    assert!(w.is_month_start(), "1936-02-01 に到達している");
    let break_day = today(&w);
    assert!(!w.is_allied(BBB, CCC));
    assert_eq!(w.truce_until(BBB, CCC), Some(break_day + 90));
    assert!(!ev.iter().any(|e| matches!(e, WorldEvent::AiCommandFailed { .. })), "{ev:?}");
    let tr = w.take_ai_trace();
    let dtr = tr.iter().find(|t| t.realm == "BBB").and_then(|t| t.diplomacy.as_ref()).expect("diplomacy トレース");
    assert_eq!(dtr.alliance_broken.as_deref(), Some("CCC"));
    assert!(tr.iter().find(|t| t.realm == "BBB").unwrap().war.is_none(), "破棄当日は宣戦検討を打ち切る");
    // 停戦中 (89 日後まで) は宣戦しない。
    days(&mut w, 89);
    assert!(w.truce_until(BBB, CCC).is_some());
    assert!(!w.at_war(BBB, CCC));
    // 停戦明け (break_day + 90) には宣戦できる。
    days(&mut w, 1);
    assert_eq!(w.truce_until(BBB, CCC), None);
    assert!(w.at_war(BBB, CCC), "90 日停戦明け後に宣戦できる");

    // 2. 共通の敵と交戦中なら破棄しない (threat_ratio を高くして共通の脅威は偽にする)。
    let sc_keep = r#"{
        "rules": { "unit_speed": 10, "defender_bonus": 1.0, "combat_damage_rate": 0, "truce_days": 30, "diplomacy": { "max_allies": 2 } },
        "ai_profiles": {
            "default": {
                "declare_war": false,
                "recruit": false,
                "alliance": { "propose": true, "threat_ratio": 0.50, "threshold": 50 }
            }
        }
    }"#;
    let mut w_shared = load(sc_keep, None);
    form(&mut w_shared, BBB, CCC);
    war(&mut w_shared, AAA, BBB);
    assert!(w_shared.at_war(AAA, BBB) && w_shared.at_war(AAA, CCC));
    let cmds_s = crate::ai::decide_daily(&w_shared, BBB);
    assert!(
        !cmds_s.iter().any(|c| matches!(c, SimCommand::BreakAlliance { .. })),
        "共通の敵と交戦中は破棄しない: {cmds_s:?}"
    );

    // 3. 共通の脅威がある間は破棄しない (AAA は 40% >= threat_ratio 0.30、BBB に隣接)。
    let mut w_threat = load(sc, None);
    form(&mut w_threat, BBB, CCC);
    let cmds_t = crate::ai::decide_daily(&w_threat, BBB);
    assert!(
        !cmds_t.iter().any(|c| matches!(c, SimCommand::BreakAlliance { .. })),
        "共通の脅威がある間は破棄しない: {cmds_t:?}"
    );

    // 4. max_allies: 2 で 1 件目 (CCC) は共通の敵で維持しつつ 2 件目 (EEE) を破棄する。
    let mut w_two = load(sc_keep, None);
    form(&mut w_two, BBB, CCC);
    war(&mut w_two, AAA, BBB); // AAA との共通の敵 (CCC と BBB が交戦中)
    form(&mut w_two, BBB, EEE); // EEE は共通の敵なし (AAA の 40% < threat_ratio 0.50)
    assert!(w_two.is_allied(BBB, CCC) && w_two.is_allied(BBB, EEE));
    let cmds_two = crate::ai::decide_daily(&w_two, BBB);
    assert_eq!(cmds_two, vec![SimCommand::BreakAlliance { a: BBB, b: EEE }]);
}

// ---- Wave 1 Step 1-A: DiplomacySnapshot 回帰テスト ----

#[test]
fn diplomacy_snapshot_matches_world_methods_across_all_pairs() {
    use crate::diplomacy::{
        alliance_acceptance_with, alliance_factors, alliance_factors_with, DiplomacySnapshot,
    };

    // 傀儡 (DDD -> BBB)・同盟 (BBB-CCC)・包囲網 (FFF -> AAA)・戦争 (AAA-FFF)・脱落 (EEE) を含む状態。
    let mut w = world(r#"{ "max_allies": 2 }"#);
    apply(
        &mut w,
        SimCommand::SetParent {
            realm: DDD,
            parent: Some(BBB),
        },
    );
    control(&mut w, 17..=18, FFF); // EEE は陸地 0・部隊 0 で脱落
    form(&mut w, BBB, CCC);
    join(&mut w, FFF, AAA);
    war(&mut w, AAA, FFF);

    let snap = DiplomacySnapshot::new(&w);
    let ids = [NONE, AAA, BBB, CCC, DDD, EEE, FFF, RealmId(99)];

    // 単体判定: 範囲外 ID・RealmId(0)・傀儡・脱落陣営を含めて完全一致。
    for &r in &ids {
        assert_eq!(
            snap.is_realm_eliminated(r),
            w.is_realm_eliminated(r),
            "is_realm_eliminated mismatch for {r:?}"
        );
        assert_eq!(
            snap.side_land_ratio(r),
            w.side_land_ratio(r),
            "side_land_ratio mismatch for {r:?}"
        );
    }
    // 独立オラクル: 20x1 帯状マップ (DDD は BBB の傀儡、P17-P18 は FFF が支配し EEE は脱落) の期待隣接。
    assert!(snap.are_neighbors(AAA, BBB));
    assert!(snap.are_neighbors(BBB, AAA));
    assert!(snap.are_neighbors(BBB, CCC));
    assert!(snap.are_neighbors(BBB, FFF)); // 傀儡 DDD (P16) と FFF (P17) が隣接
    assert!(snap.are_neighbors(DDD, CCC)); // 傀儡 ID も最上位 BBB へ射影される
    assert!(!snap.are_neighbors(AAA, CCC));
    assert!(!snap.are_neighbors(AAA, FFF));
    assert!(!snap.are_neighbors(CCC, FFF));
    assert!(!snap.are_neighbors(EEE, FFF));
    assert!(!snap.are_neighbors(AAA, EEE));

    // 全ペア: RealmId(0)・傀儡・最上位を含む。
    let in_world_ids = [NONE, AAA, BBB, CCC, DDD, EEE, FFF];
    for &a in &in_world_ids {
        for &b in &in_world_ids {
            assert_eq!(
                alliance_acceptance_with(&w, &snap, a, b),
                alliance_acceptance(&w, a, b),
                "alliance_acceptance mismatch for ({a:?}, {b:?})"
            );
            assert_eq!(
                w.preview_war_callers_with(&snap, a, b),
                w.preview_war_callers(a, b),
                "preview_war_callers mismatch for ({a:?}, {b:?})"
            );
            let (ta, tb) = (w.top_realm(a), w.top_realm(b));
            if ta.0 != 0 && tb.0 != 0 && w.realm(ta).is_some() && w.realm(tb).is_some() {
                let prof = w.ai_profile(tb).alliance;
                assert_eq!(
                    alliance_factors_with(&w, &snap, ta, tb, &prof),
                    alliance_factors(&w, ta, tb, &prof),
                    "alliance_factors mismatch for ({ta:?}, {tb:?}) from ({a:?}, {b:?})"
                );
            }
        }
    }
}

#[test]
fn diplomacy_disabled_keeps_threshold_for_custom_default_and_missing_targets() {
    use crate::ai_profile::AiAlliance;
    use crate::diplomacy::{alliance_acceptance_with, DiplomacySnapshot};

    let w = load(
        &scenario(None, None, r#", "picky": { "alliance": { "threshold": 42 } }"#),
        Some("picky"),
    );
    let snap = DiplomacySnapshot::new(&w);
    let cases = [
        (FFF, Fixed::from_int(42)),
        (BBB, AiAlliance::default().threshold),
        (RealmId(99), AiAlliance::default().threshold),
        (NONE, AiAlliance::default().threshold),
    ];
    for (target, expected_threshold) in cases {
        let v1 = alliance_acceptance(&w, EEE, target);
        let v2 = alliance_acceptance_with(&w, &snap, EEE, target);
        assert_eq!(v1, v2, "target={target:?}");
        assert!(!v1.accept, "target={target:?}");
        assert_eq!(v1.reason, AllianceReason::DiplomacyDisabled, "target={target:?}");
        assert_eq!(v1.factors.threshold, expected_threshold, "target={target:?}");
    }
}

#[test]
fn diplomacy_snapshot_does_not_panic_on_out_of_range_ids() {
    use crate::diplomacy::{alliance_acceptance_with, DiplomacySnapshot};

    let mut w = world("{}");
    spawn(&mut w, BBB, 9);
    // ロード検証を迂回して壊れた ID を直接書き込む。
    if let Some(prov) = w.provinces.get_mut(1) {
        prov.controller = Some(RealmId(99));
    }
    if let Some(realm) = w.realms.get_mut(usize::from(DDD.0)) {
        realm.parent = Some(RealmId(88));
    }
    if let Some(unit) = w.units.get_mut(0) {
        unit.owner = RealmId(77);
    }

    let snap = DiplomacySnapshot::new(&w);
    let oob = RealmId(123);
    for r in [NONE, AAA, BBB, DDD, RealmId(77), RealmId(88), RealmId(99), oob] {
        let _ = snap.is_realm_eliminated(r);
        let _ = snap.side_land_ratio(r);
        let _ = snap.are_neighbors(r, BBB);
        let _ = snap.are_neighbors(BBB, r);
        let _ = alliance_acceptance_with(&w, &snap, r, BBB);
        let _ = alliance_acceptance_with(&w, &snap, BBB, r);
        let _ = w.preview_war_callers_with(&snap, r, BBB);
        let _ = w.preview_war_callers_with(&snap, BBB, r);
    }
}
