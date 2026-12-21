//! M5b Step 2 (講和の受諾判定・提案と応答・AI の講和) の単体テスト。
//!
//! 帯状マップ (`units_tests.rs`): AAA = P1-P3 (首都 P1)、BBB = P4-P6 (首都 P4)、CCC = P7、DDD = P8。
//! 県の価値はすべて 1 (勝利点なし)、戦闘の損害 0。

use crate::cession::PeaceTerms;
use crate::command::SimCommand;
use crate::console_parser::{parse_console_line, ConsoleAction};
use crate::fixed::Fixed;
use crate::peace::{peace_acceptance, PeaceReason, PeaceVerdict, PendingPeace, WarDates};
use crate::save::{SaveError, WorldSave, SAVE_FORMAT_VERSION};
use crate::test_support::assert_save_load_trajectory_eq;
use crate::types::{CommandError, RealmId, WorldEvent};
use crate::units::tests::{apply, p, set_parent, war, write_strip, AAA, BBB, CCC, DDD};
use crate::world::World;

const DAY: u64 = 24;

const PROVINCES: &str = r#"{"sea_rgb":[0,0,255],"provinces":[
    {"id":1,"name":"P1","rgb":[1,1,1],"state_id":1,"tags":["capital"]},
    {"id":2,"name":"P2","rgb":[2,2,2],"state_id":1},
    {"id":3,"name":"P3","rgb":[3,3,3],"state_id":1},
    {"id":4,"name":"P4","rgb":[4,4,4],"state_id":2,"tags":["capital"]},
    {"id":5,"name":"P5","rgb":[5,5,5],"state_id":2},
    {"id":6,"name":"P6","rgb":[6,6,6],"state_id":2},
    {"id":7,"name":"P7","rgb":[7,7,7],"state_id":3},
    {"id":8,"name":"P8","rgb":[8,8,8],"state_id":4},
    {"id":9,"name":"Sea","rgb":[9,9,9],"kind":"sea"},
    {"id":10,"name":"Alps","rgb":[10,10,10],"kind":"impassable","state_id":2}]}"#;

fn try_world(peace: &str, rules: &str) -> Result<World, crate::types::LoadError> {
    let scenario = format!(
        r#"{{ "rules": {{ "unit_speed": 500, "combat_damage_rate": 0, "capital_tag": "capital",
            "truce_days": 30 {rules} }},
          "ai_profiles": {{ "default": {{ "declare_war": false, "recruit": false, "peace": {peace} }} }} }}"#
    );
    let dir = write_strip(Some(&scenario), None);
    std::fs::write(dir.join("data/provinces.json"), PROVINCES).unwrap();
    World::load_from_dir(dir)
}

/// `peace` = `ai_profiles.default.peace` の JSON、`rules` = 追加の規則 (`, "key": value` の形)。
fn world(peace: &str, rules: &str) -> World {
    try_world(peace, rules).unwrap_or_else(|e| panic!("{e}"))
}

fn occupy(w: &mut World, province: u16, realm: RealmId) {
    apply(w, SimCommand::SetController { province: p(province), realm });
}

fn verdict(w: &World, proposer: RealmId, target: RealmId, terms: PeaceTerms) -> PeaceVerdict {
    peace_acceptance(w, proposer, target, terms)
}

fn milli(v: i64) -> Fixed {
    Fixed::from_milli(v)
}

fn answers(events: &[WorldEvent]) -> Vec<WorldEvent> {
    events
        .iter()
        .filter(|e| matches!(e, WorldEvent::PeaceAnswered { .. } | WorldEvent::PeaceProposed { .. }))
        .cloned()
        .collect()
}

fn has_war_ended(events: &[WorldEvent]) -> bool {
    events.iter().any(|e| matches!(e, WorldEvent::WarEnded { .. }))
}

/// 1 日ずつ進めて、`f` が真になった日のイベントと日付を返す (`max_days` 日まで)。
fn run_until(w: &mut World, max_days: u64, f: impl Fn(&[WorldEvent]) -> bool) -> (u64, Vec<WorldEvent>) {
    for _ in 0..max_days {
        let ev = w.step_n(DAY as u32).unwrap();
        if f(&ev) {
            return (w.clock.day_index(), ev);
        }
    }
    panic!("{max_days} 日以内に起きない");
}

// ---- 受諾判定 ----

#[test]
fn the_loser_accepts_and_the_winner_refuses_white_peace() {
    let mut w = world(r#"{ "cession": 5 }"#, "");
    war(&mut w, AAA, BBB);
    occupy(&mut w, 5, AAA);
    // BBB は 3 県のうち 1 県を失っている: 占領の項 2 × (0 − 1/3)。
    let loser = verdict(&w, AAA, BBB, PeaceTerms::White);
    assert!(loser.accept);
    assert_eq!(loser.reason, PeaceReason::Losing);
    assert_eq!(loser.factors.occupation, milli(-666));
    assert_eq!(loser.factors.score, milli(-666));
    assert_eq!(loser.factors.strength, Fixed::ZERO, "部隊が無ければ兵力の項は 0");
    let winner = verdict(&w, BBB, AAA, PeaceTerms::White);
    assert!(!winner.accept);
    assert_eq!(winner.reason, PeaceReason::CanStillFight);
    assert_eq!(winner.factors.score, milli(666));

    // 割譲 (重み 5): 負けている側には割譲が重すぎる。勝っている側には有利。
    let loser = verdict(&w, AAA, BBB, PeaceTerms::CedeOccupied);
    assert!(!loser.accept);
    assert_eq!(loser.reason, PeaceReason::CessionTooLarge);
    assert_eq!(loser.factors.cession, milli(1665));
    let winner = verdict(&w, BBB, AAA, PeaceTerms::CedeOccupied);
    assert!(winner.accept);
    assert_eq!(winner.reason, PeaceReason::FavorableTerms);
    assert_eq!(winner.factors.cession, milli(-1665));

    // 判定は状態を変えない。
    let before = w.state_hash();
    let _ = verdict(&w, AAA, BBB, PeaceTerms::CedeOccupied);
    assert_eq!(w.state_hash(), before);
}

#[test]
fn equal_sides_sit_exactly_on_the_threshold() {
    let mut w = world("{}", "");
    war(&mut w, AAA, BBB);
    // 何も起きていない戦争: score 0 は閾値 0 未満ではないので拒否。
    let v = verdict(&w, AAA, BBB, PeaceTerms::White);
    assert_eq!(v.factors.score, Fixed::ZERO);
    assert!(!v.accept);
    assert_eq!(v.reason, PeaceReason::CanStillFight);
    // 閾値が正なら受ける。負の項が無いときの理由は膠着。
    let mut w = world(r#"{ "threshold": 0.001 }"#, "");
    war(&mut w, AAA, BBB);
    let v = verdict(&w, AAA, BBB, PeaceTerms::White);
    assert!(v.accept);
    assert_eq!(v.reason, PeaceReason::Stalemate);
    // 戦争中でない組・同じ陣営。
    let v = verdict(&w, AAA, CCC, PeaceTerms::White);
    assert!(!v.accept);
    assert_eq!(v.reason, PeaceReason::NotAtWar);
    assert_eq!(verdict(&w, AAA, AAA, PeaceTerms::White).reason, PeaceReason::NotAtWar);
}

#[test]
fn the_capital_counts_only_between_the_two_sides() {
    let mut w = world(r#"{ "capital": 3 }"#, "");
    war(&mut w, AAA, BBB);
    occupy(&mut w, 4, AAA); // BBB の本来の首都
    let loser = verdict(&w, AAA, BBB, PeaceTerms::White);
    assert!(loser.accept);
    assert_eq!(loser.reason, PeaceReason::CapitalLost);
    assert_eq!(loser.factors.capital, Fixed::from_int(-3));
    let winner = verdict(&w, BBB, AAA, PeaceTerms::White);
    assert_eq!(winner.factors.capital, Fixed::from_int(3));
    assert!(!winner.accept);
    // 首都は割譲できないので、割譲講和でも割譲の項は 0。
    assert_eq!(verdict(&w, AAA, BBB, PeaceTerms::CedeOccupied).factors.cession, Fixed::ZERO);

    // 第三の陣営に取られた首都は、この講和で戻らないので数えない。
    let mut x = world(r#"{ "capital": 3 }"#, "");
    war(&mut x, AAA, BBB);
    war(&mut x, CCC, BBB);
    occupy(&mut x, 4, CCC);
    let v = verdict(&x, AAA, BBB, PeaceTerms::White);
    assert_eq!(v.factors.capital, Fixed::ZERO);
    assert_eq!(verdict(&x, CCC, BBB, PeaceTerms::White).factors.capital, Fixed::from_int(-3));
}

#[test]
fn strength_long_wars_stalemates_and_weariness_push_towards_peace() {
    // 兵力: 部隊のある側は 1、無い側は −1。
    let mut w = world("{}", "");
    apply(&mut w, SimCommand::SpawnUnit { owner: AAA, province: p(1), unit_type: None });
    war(&mut w, AAA, BBB);
    assert_eq!(verdict(&w, BBB, AAA, PeaceTerms::White).factors.strength, Fixed::ONE);
    let weak = verdict(&w, AAA, BBB, PeaceTerms::White);
    assert_eq!(weak.factors.strength, -Fixed::ONE);
    assert_eq!(weak.reason, PeaceReason::Losing);

    // 期間: 1 年で −per_year。
    let mut w = world(r#"{ "per_year": 1 }"#, "");
    war(&mut w, AAA, BBB);
    w.step_n((365 * DAY) as u32).unwrap();
    assert_eq!(w.war_days(AAA, BBB), 365);
    let v = verdict(&w, AAA, BBB, PeaceTerms::White);
    assert_eq!(v.factors.days, 365);
    assert_eq!(v.factors.duration, -Fixed::ONE);
    assert!(v.accept);
    assert_eq!(v.reason, PeaceReason::LongWar);

    // 膠着: 最後に支配が変わってからの日数。支配が変わると 0 に戻る。
    let mut w = world(r#"{ "per_year": 0, "stalled_per_year": 2 }"#, "");
    war(&mut w, AAA, BBB);
    w.step_n((365 * DAY) as u32).unwrap();
    let v = verdict(&w, AAA, BBB, PeaceTerms::White);
    assert_eq!(v.factors.stalled_days, 365);
    assert_eq!(v.factors.stalemate, Fixed::from_int(-2));
    assert_eq!(v.reason, PeaceReason::Stalemate);
    occupy(&mut w, 5, AAA);
    assert_eq!(w.war_dates(AAA, BBB).unwrap().front_moved, 365);
    assert_eq!(verdict(&w, AAA, BBB, PeaceTerms::White).factors.stalled_days, 0);
    // 第三の陣営との間の支配の変化は数えない。
    w.step_n(DAY as u32).unwrap();
    war(&mut w, CCC, BBB);
    occupy(&mut w, 6, CCC);
    assert_eq!(w.war_dates(AAA, BBB).unwrap().front_moved, 365);

    // 厭戦: 陣営を束縛した式 (ここでは支配する陸地の数)。
    let mut w = world(r#"{ "weariness": "realm.land_count" }"#, "");
    war(&mut w, AAA, BBB);
    let v = verdict(&w, AAA, BBB, PeaceTerms::White);
    assert_eq!(v.factors.weariness, Fixed::from_int(-3));
    assert_eq!(v.reason, PeaceReason::WarWeariness);
}

#[test]
fn profiles_validate_peace_weights_and_weariness() {
    assert!(try_world(r#"{ "weariness": "realm.land_count > 1" }"#, "").is_err(), "bool の式");
    assert!(try_world(r#"{ "weariness": "realm.no_such_thing" }"#, "").is_err());
    assert!(try_world(r#"{ "weariness": "" }"#, "").is_err());
    assert!(try_world(r#"{ "capital": 101 }"#, "").is_err());
    assert!(try_world(r#"{ "per_year": -1 }"#, "").is_err());
    assert!(try_world(r#"{ "threshold": -101 }"#, "").is_err());
    assert!(try_world(r#"{ "min_days": 36501 }"#, "").is_err());
    assert!(try_world(r#"{ "bogus": 1 }"#, "").is_err());
    assert!(try_world("{}", r#", "peace_proposal_days": 0"#).is_err());
    // 重みは data_hash に入る。
    assert_ne!(world("{}", "").data_hash(), world(r#"{ "per_year": 1 }"#, "").data_hash());
    assert_ne!(world("{}", "").data_hash(), world("{}", r#", "peace_proposal_days": 7"#).data_hash());
    // 書かなければ既定値。
    let w = world("{}", "");
    let peace = w.ai_profile(AAA).peace;
    assert!(!peace.propose);
    assert_eq!(peace.min_days, crate::ai_profile::DEFAULT_PEACE_MIN_DAYS);
}

#[test]
fn reason_codes_are_stable_and_translated() {
    let mut codes = std::collections::BTreeSet::new();
    for r in PeaceReason::ALL {
        assert!(codes.insert(r.code()), "重複: {}", r.code());
        assert_eq!(serde_json::to_string(&r).unwrap(), format!("\"{}\"", r.code()));
        assert!(!r.text_ja().is_empty());
        assert_eq!(r.to_string(), r.text_ja());
    }
    assert_eq!(PeaceReason::CapitalLost.text_ja(), "首都を失っている");
    assert_eq!(PeaceReason::CanStillFight.text_ja(), "まだ戦える");
}

// ---- 提案と応答のコマンド ----

#[test]
fn player_proposals_wait_for_an_answer() {
    let mut w = world("{}", "");
    war(&mut w, AAA, BBB);
    let ev = apply(&mut w, SimCommand::ProposePeace { from: AAA, to: BBB, terms: PeaceTerms::CedeOccupied });
    assert_eq!(
        ev,
        [WorldEvent::PeaceProposed { from: AAA, to: BBB, terms: PeaceTerms::CedeOccupied, expires_day: 30 }]
    );
    assert_eq!(w.peace_proposals_to(BBB).len(), 1);
    assert!(w.peace_proposals_to(AAA).is_empty());
    assert_eq!(w.peace_proposal_between(BBB, AAA).unwrap().from, AAA);
    // 同じ組の提案はどちら向きでも 1 件まで。
    for (from, to) in [(AAA, BBB), (BBB, AAA)] {
        let err = w.apply_command(SimCommand::ProposePeace { from, to, terms: PeaceTerms::White }).unwrap_err();
        assert!(matches!(err, CommandError::PeaceProposalPending { from: AAA, to: BBB }), "{err}");
    }
    // 向きが違う応答・戦争中でない組。
    let err = w.apply_command(SimCommand::RespondPeace { from: BBB, to: AAA, accept: true }).unwrap_err();
    assert!(matches!(err, CommandError::NoPeaceProposal { from: BBB, to: AAA }), "{err}");
    assert!(w.apply_command(SimCommand::ProposePeace { from: AAA, to: CCC, terms: PeaceTerms::White }).is_err());

    // 拒否: 戦争は続く。
    let ev = apply(&mut w, SimCommand::RespondPeace { from: AAA, to: BBB, accept: false });
    assert_eq!(
        ev,
        [WorldEvent::PeaceAnswered {
            from: AAA,
            to: BBB,
            terms: PeaceTerms::CedeOccupied,
            accepted: false,
            reason: PeaceReason::PlayerChoice
        }]
    );
    assert!(w.at_war(AAA, BBB) && w.peace_proposals().is_empty());

    // 受諾: 割譲講和と停戦。
    occupy(&mut w, 5, AAA);
    apply(&mut w, SimCommand::ProposePeace { from: BBB, to: AAA, terms: PeaceTerms::CedeOccupied });
    let ev = apply(&mut w, SimCommand::RespondPeace { from: BBB, to: AAA, accept: true });
    assert!(matches!(ev[0], WorldEvent::PeaceAnswered { accepted: true, reason: PeaceReason::PlayerChoice, .. }));
    assert!(has_war_ended(&ev));
    assert!(!w.at_war(AAA, BBB));
    assert_eq!(w.province_owner(p(5)), AAA);
    assert_eq!(w.truce_until(AAA, BBB), Some(30));
    assert!(w.war_dates(AAA, BBB).is_none(), "戦争の日付も消える");

    // 戦争が他の方法で終わると、保留中の提案は黙って消える。
    let mut x = world("{}", "");
    war(&mut x, AAA, CCC);
    apply(&mut x, SimCommand::ProposePeace { from: AAA, to: CCC, terms: PeaceTerms::White });
    let ev = apply(&mut x, SimCommand::MakePeace { a: CCC, b: AAA, terms: PeaceTerms::White });
    assert!(answers(&ev).is_empty());
    assert!(x.peace_proposals().is_empty());
}

#[test]
fn proposals_to_an_ai_are_answered_at_once() {
    let mut w = world("{}", "");
    apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    war(&mut w, AAA, BBB);
    // 互角: 拒否 (提案は保留にならない)。
    let ev = apply(&mut w, SimCommand::ProposePeace { from: AAA, to: BBB, terms: PeaceTerms::White });
    assert_eq!(
        ev,
        [WorldEvent::PeaceAnswered {
            from: AAA,
            to: BBB,
            terms: PeaceTerms::White,
            accepted: false,
            reason: PeaceReason::CanStillFight
        }]
    );
    assert!(w.at_war(AAA, BBB) && w.peace_proposals().is_empty());
    // BBB が劣勢なら受ける。
    occupy(&mut w, 5, AAA);
    let ev = apply(&mut w, SimCommand::ProposePeace { from: AAA, to: BBB, terms: PeaceTerms::White });
    assert!(matches!(ev[0], WorldEvent::PeaceAnswered { accepted: true, reason: PeaceReason::Losing, .. }));
    assert!(has_war_ended(&ev));
    assert_eq!(w.province(p(5)).unwrap().controller, Some(BBB), "白紙講和で占領地は戻る");
}

#[test]
fn console_propose_and_respond() {
    let w = world("{}", "");
    let parse = |line: &str| parse_console_line(&w, line);
    let propose = |terms| ConsoleAction::Sim(SimCommand::ProposePeace { from: AAA, to: BBB, terms });
    assert_eq!(parse("propose AAA BBB").unwrap(), propose(PeaceTerms::White));
    assert_eq!(parse("propose aaa bbb cede").unwrap(), propose(PeaceTerms::CedeOccupied));
    assert!(parse("propose AAA BBB annex").is_err());
    let respond = |accept| ConsoleAction::Sim(SimCommand::RespondPeace { from: AAA, to: BBB, accept });
    assert_eq!(parse("respond AAA BBB yes").unwrap(), respond(true));
    assert_eq!(parse("respond AAA BBB n").unwrap(), respond(false));
    assert!(parse("respond AAA BBB").is_err());
    assert!(parse("respond AAA BBB maybe").is_err());
}

// ---- AI の講和 ----

#[test]
fn ai_sides_make_peace_with_each_other_on_the_first_of_the_month() {
    let mut base = world(r#"{ "propose": true, "per_year": 100, "min_days": 1 }"#, "");
    for r in [AAA, BBB] {
        apply(&mut base, SimCommand::SetRealmAi { realm: r, enabled: true });
    }
    war(&mut base, AAA, BBB);
    let mut w = base.clone();
    let (day, ev) = run_until(&mut w, 62, has_war_ended);
    assert!(w.is_month_start(), "日 {day}");
    assert!(day >= 1);
    // AAA (ID の小さい方) が先に検討し、割譲 → 白紙の順で双方が受ける最初の条件にする。
    assert_eq!(
        answers(&ev),
        [WorldEvent::PeaceAnswered {
            from: AAA,
            to: BBB,
            terms: PeaceTerms::CedeOccupied,
            accepted: true,
            reason: PeaceReason::LongWar
        }]
    );
    assert!(!ev.iter().any(|e| matches!(e, WorldEvent::AiCommandFailed { .. })), "{ev:?}");
    assert!(!w.at_war(AAA, BBB));
    assert!(w.truce_until(AAA, BBB).is_some());
    assert!(w.all_war_dates().is_empty());
    // 同じ入力なら同じ日に同じ講和 (決定論)。
    let mut again = base.clone();
    assert_eq!(run_until(&mut again, 62, has_war_ended), (day, ev));
    assert_eq!(again.state_hash(), w.state_hash());

    // propose が無い (既定) AI は講和しない。
    let mut quiet = world(r#"{ "per_year": 100, "min_days": 1 }"#, "");
    for r in [AAA, BBB] {
        apply(&mut quiet, SimCommand::SetRealmAi { realm: r, enabled: true });
    }
    war(&mut quiet, AAA, BBB);
    quiet.step_n((62 * DAY) as u32).unwrap();
    assert!(quiet.at_war(AAA, BBB));
}

#[test]
fn ai_proposals_to_the_player_expire_deterministically() {
    let mut base = world(
        r#"{ "propose": true, "per_year": 100, "min_days": 1 }"#,
        r#", "peace_proposal_days": 5"#,
    );
    apply(&mut base, SimCommand::SetRealmAi { realm: AAA, enabled: true });
    war(&mut base, AAA, BBB);
    let mut w = base.clone();
    let proposed = |ev: &[WorldEvent]| ev.iter().any(|e| matches!(e, WorldEvent::PeaceProposed { .. }));
    let (day, ev) = run_until(&mut w, 62, proposed);
    assert!(w.is_month_start());
    assert_eq!(
        answers(&ev),
        [WorldEvent::PeaceProposed { from: AAA, to: BBB, terms: PeaceTerms::CedeOccupied, expires_day: day + 5 }]
    );
    assert_eq!(w.peace_proposals_to(BBB).len(), 1);
    // 期限の前日までは保留のまま。期限の日の日次処理で拒否になる。
    w.step_n((4 * DAY) as u32).unwrap();
    assert_eq!(w.peace_proposals().len(), 1);
    let ev = w.step_n(DAY as u32).unwrap();
    assert_eq!(w.clock.day_index(), day + 5);
    assert_eq!(
        answers(&ev),
        [WorldEvent::PeaceAnswered {
            from: AAA,
            to: BBB,
            terms: PeaceTerms::CedeOccupied,
            accepted: false,
            reason: PeaceReason::Expired
        }]
    );
    assert!(w.peace_proposals().is_empty() && w.at_war(AAA, BBB));
    // 次の月初にまた提案する。
    let (next, _) = run_until(&mut w, 40, proposed);
    assert!(next > day + 5 && w.is_month_start());

    // プレイヤーが答えれば講和する。
    let mut x = base.clone();
    run_until(&mut x, 62, proposed);
    let ev = apply(&mut x, SimCommand::RespondPeace { from: AAA, to: BBB, accept: true });
    assert!(has_war_ended(&ev));
}

#[test]
fn switching_the_receiver_to_ai_withdraws_its_pending_proposals() {
    let mut w = world("{}", "");
    war(&mut w, AAA, BBB);
    apply(&mut w, SimCommand::ProposePeace { from: AAA, to: BBB, terms: PeaceTerms::White });
    assert_eq!(w.peace_proposals_to(BBB).len(), 1);
    // 提案した側を AI にしても提案は残る。
    apply(&mut w, SimCommand::SetRealmAi { realm: AAA, enabled: true });
    assert_eq!(w.peace_proposals().len(), 1);
    let ev = apply(&mut w, SimCommand::SetRealmAi { realm: BBB, enabled: true });
    assert_eq!(
        answers(&ev),
        [WorldEvent::PeaceAnswered {
            from: AAA,
            to: BBB,
            terms: PeaceTerms::White,
            accepted: false,
            reason: PeaceReason::Expired
        }]
    );
    assert!(w.peace_proposals().is_empty() && w.at_war(AAA, BBB));
}

// ---- 状態・セーブ ----

#[test]
fn war_dates_are_recorded_only_for_scenarios_with_peace_weights() {
    let mut w = crate::units::tests::strip();
    assert!(!w.peace_ai_enabled());
    war(&mut w, AAA, BBB);
    assert!(w.all_war_dates().is_empty());
    assert_eq!(w.war_days(AAA, BBB), 0);

    let mut w = world("{}", "");
    assert!(w.peace_ai_enabled());
    war(&mut w, AAA, BBB);
    assert_eq!(w.war_dates(BBB, AAA).unwrap().started, 0);
    // 戦争の日付と保留中の提案は state_hash に入る。
    let mut x = w.clone();
    x.war_started.clear();
    assert_ne!(x.state_hash(), w.state_hash());
    let mut y = w.clone();
    apply(&mut y, SimCommand::ProposePeace { from: AAA, to: BBB, terms: PeaceTerms::White });
    assert_ne!(y.state_hash(), w.state_hash());
    apply(&mut y, SimCommand::RespondPeace { from: AAA, to: BBB, accept: false });
    assert_eq!(y.state_hash(), w.state_hash());
}

#[test]
fn pending_proposals_survive_save_load() {
    let base = world("{}", r#", "peace_proposal_days": 2"#);
    let setup = |w: &mut World| {
        war(w, AAA, BBB);
        occupy(w, 5, AAA);
        apply(w, SimCommand::ProposePeace { from: AAA, to: BBB, terms: PeaceTerms::CedeOccupied });
    };
    // 継続区間の中で期限が来る。
    let events = assert_save_load_trajectory_eq(&base, setup, 30, 2 * DAY);
    assert!(events.iter().any(|e| matches!(e, WorldEvent::PeaceAnswered { reason: PeaceReason::Expired, .. })));

    let mut w = base.clone();
    setup(&mut w);
    let save = w.to_save();
    assert_eq!(save.save_format_version, SAVE_FORMAT_VERSION);
    assert_eq!(SAVE_FORMAT_VERSION, 10);
    let text = save.to_json_pretty();
    assert!(text.contains("\"peace_proposals\"") && text.contains("\"war_started\""), "{text}");

    let edit = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        f(&mut v);
        base.clone().apply_save(&WorldSave::from_json(&v.to_string()).unwrap())
    };
    assert!(edit(&|_| {}).is_ok());
    // v8 のセーブに講和の状態があるのは不正。
    let err = edit(&|v| v["save_format_version"] = 8.into()).unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    // 期限切れ・戦争中でない組・逆向きの重複。
    let err = edit(&|v| v["peace_proposals"][0]["expires_day"] = 0.into()).unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    let err = edit(&|v| v["peace_proposals"][0]["to"] = 3.into()).unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    let err = edit(&|v| {
        let first = v["peace_proposals"][0].clone();
        let mut rev = first.clone();
        rev["from"] = first["to"].clone();
        rev["to"] = first["from"].clone();
        v["peace_proposals"] = serde_json::json!([first, rev]);
    })
    .unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    // 戦争の日付: 戦争の無い組・前後の逆転・未来の日付。
    let err = edit(&|v| v["war_started"][0]["b"] = 3.into()).unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    let err = edit(&|v| v["war_started"][0]["day"] = 5.into()).unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
}

#[test]
fn v8_saves_load_without_peace_state() {
    let w = world("{}", "");
    let mut v: serde_json::Value = serde_json::from_str(&w.to_save().to_json_pretty()).unwrap();
    assert!(v.get("peace_proposals").is_none() && v.get("war_started").is_none());
    v["save_format_version"] = 8.into();
    let mut loaded = w.clone();
    loaded.step();
    loaded.apply_save(&WorldSave::from_json(&v.to_string()).unwrap()).unwrap();
    assert_eq!(loaded.state_hash(), w.state_hash());
    assert!(loaded.peace_proposals().is_empty() && loaded.all_war_dates().is_empty());
}

// ---- 陣営の組み替え後の記録の整理 (Step 2 レビュー追補) ----

#[test]
fn set_parent_prunes_old_top_pairs_and_keeps_the_surviving_war() {
    let mut w = world("{}", "");
    war(&mut w, AAA, BBB);
    war(&mut w, AAA, CCC);
    apply(&mut w, SimCommand::ProposePeace { from: AAA, to: BBB, terms: PeaceTerms::White });
    apply(&mut w, SimCommand::ProposePeace { from: AAA, to: CCC, terms: PeaceTerms::CedeOccupied });
    w.step_n(DAY as u32).unwrap();
    occupy(&mut w, 5, AAA);
    assert_eq!(w.war_dates(AAA, BBB).unwrap().front_moved, 1);
    assert_eq!(w.war_dates(AAA, CCC).unwrap().front_moved, 0);

    // BBB を CCC の属国にする: AAA-BBB 戦争は終わり、AAA-CCC 戦争は続く。
    set_parent(&mut w, BBB, Some(CCC));
    assert_eq!(w.realm(BBB).unwrap().parent, Some(CCC));
    assert!(w.at_war(AAA, CCC) && !w.wars().contains(&(AAA, BBB)));
    let wars: Vec<_> = w.all_war_dates().keys().copied().collect();
    assert_eq!(wars, vec![(AAA, CCC)]);
    assert_eq!(
        w.all_war_dates()[&(AAA, CCC)].front_moved,
        0,
        "復帰イベントを継続中の AAA-CCC の前線移動に数えない"
    );
    let proposals = w.peace_proposals();
    assert_eq!(proposals.len(), 1);
    assert_eq!((proposals[0].from, proposals[0].to), (AAA, CCC));
    assert_eq!(proposals[0].terms, PeaceTerms::CedeOccupied);
}

#[test]
fn annex_clears_ended_war_state_and_next_war_starts_fresh() {
    let mut w = world("{}", "");
    war(&mut w, AAA, BBB);
    apply(&mut w, SimCommand::ProposePeace { from: AAA, to: BBB, terms: PeaceTerms::White });
    w.step_n(DAY as u32).unwrap();
    apply(&mut w, SimCommand::Annex { target: BBB, by: CCC });
    assert!(w.all_war_dates().is_empty() && w.peace_proposals().is_empty());
    assert!(w.wars().is_empty());
    // 併合後の新しい最上位陣営どうしの宣戦は今日から始まる。
    war(&mut w, AAA, CCC);
    let d = w.war_dates(AAA, CCC).unwrap();
    assert_eq!((d.started, d.front_moved), (1, 1));
}

#[test]
fn prune_war_state_drops_pairs_that_are_not_current_top_realm_wars() {
    let mut w = world("{}", "");
    war(&mut w, AAA, BBB);
    war(&mut w, AAA, CCC);
    apply(&mut w, SimCommand::ProposePeace { from: AAA, to: BBB, terms: PeaceTerms::White });
    apply(&mut w, SimCommand::ProposePeace { from: AAA, to: CCC, terms: PeaceTerms::White });
    let today = w.clock.day_index();
    // 属国の付け替え後に古い最上位陣営の組の記録だけが残った状態を作る。
    w.realms[BBB.0 as usize].parent = Some(CCC);
    w.lookup_dirty = true;
    w.war_started
        .insert((CCC, DDD), WarDates { started: today, front_moved: today });
    w.peace_proposals.insert(
        (DDD, AAA),
        PendingPeace { terms: PeaceTerms::White, expires_day: today + 5 },
    );
    assert!(
        w.at_war(AAA, BBB),
        "古い組は最上位に写すと AAA-CCC 戦争になるが、BBB 自身は最上位でない"
    );
    // 無関係な陣営の付け替えでも prune_war_state が走る。
    set_parent(&mut w, DDD, Some(CCC));
    let wars: Vec<_> = w.all_war_dates().keys().copied().collect();
    assert_eq!(wars, vec![(AAA, CCC)]);
    let proposals: Vec<_> = w.peace_proposals().iter().map(|p| (p.from, p.to)).collect();
    assert_eq!(proposals, vec![(AAA, CCC)]);
}

#[test]
fn pruned_war_state_round_trips_through_save_load() {
    let base = world("{}", r#", "peace_proposal_days": 1"#);
    let setup = |w: &mut World| {
        war(w, AAA, BBB);
        war(w, AAA, CCC);
        apply(w, SimCommand::ProposePeace { from: AAA, to: BBB, terms: PeaceTerms::White });
        apply(w, SimCommand::ProposePeace { from: AAA, to: CCC, terms: PeaceTerms::CedeOccupied });
        set_parent(w, BBB, Some(CCC));
    };
    let events = assert_save_load_trajectory_eq(&base, setup, 1, 2 * DAY);
    assert!(events.iter().any(|e| matches!(
        e,
        WorldEvent::PeaceAnswered {
            from,
            to,
            reason: PeaceReason::Expired,
            ..
        } if *from == AAA && *to == CCC
    )));
}
