//! M5b Step 1 (県ごとの所有の上書き・割譲講和・停戦) の単体テスト。
//!
//! 帯状マップ (`units_tests.rs`) と、県単位の所有が効くことを試作シナリオ (`assets/prototype`) の
//! 「中部」(10 県で 1 ステート) と「東北」で確かめる。

use std::path::Path;

use crate::cession::{Cession, PeaceTerms};
use crate::command::SimCommand;
use crate::console_parser::{parse_console_line, ConsoleAction};
use crate::save::{SaveError, WorldSave, SAVE_FORMAT_VERSION};
use crate::script::{Bindings, Value};
use crate::test_support::{assert_save_load_trajectory_eq, TempDir};
use crate::types::{CommandError, MapMode, ProvinceId, RealmId, StateId, WorldEvent};
use crate::units::tests::{apply, p, war, write_strip, AAA, BBB, CCC, DDD};
use crate::world::World;

const DAY: u64 = 24;

fn peace(w: &mut World, a: RealmId, b: RealmId, terms: PeaceTerms) -> Vec<WorldEvent> {
    apply(w, SimCommand::MakePeace { a, b, terms })
}

fn occupy(w: &mut World, province: u16, realm: RealmId) {
    apply(w, SimCommand::SetController { province: p(province), realm });
}

fn owner_events(events: &[WorldEvent]) -> Vec<(ProvinceId, RealmId, RealmId)> {
    events
        .iter()
        .filter_map(|e| match *e {
            WorldEvent::ProvinceOwnerChanged { province, from, to } => Some((province, from, to)),
            _ => None,
        })
        .collect()
}

fn position(events: &[WorldEvent], f: impl Fn(&WorldEvent) -> bool) -> usize {
    events.iter().position(f).unwrap_or_else(|| panic!("見つからない: {events:?}"))
}

fn strip_with(scenario: &str) -> World {
    World::load_from_dir(write_strip(Some(scenario), None)).unwrap()
}

/// 帯状マップ (首都なし)。ステート 1 = P1-P3 (AAA)、2 = P4-P6 + 通行不可 P10 (BBB)、3 = P7 (CCC)、4 = P8 (DDD)。
fn strip() -> World {
    strip_with(r#"{ "rules": { "unit_speed": 500 } }"#)
}

// ---- 試作シナリオ ----

fn prototype() -> World {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype");
    World::load_from_dir(dir).unwrap()
}

fn tag(w: &World, t: &str) -> RealmId {
    w.realm_by_tag(t).unwrap()
}

fn prov(w: &World, name: &str) -> ProvinceId {
    w.provinces.iter().find(|q| q.name == name).unwrap_or_else(|| panic!("{name}")).id
}

fn state_of(w: &World, name: &str) -> StateId {
    w.states.iter().find(|s| s.name == name).unwrap().id
}

fn land_of(w: &World, state: StateId) -> Vec<ProvinceId> {
    w.state(state)
        .unwrap()
        .provinces
        .iter()
        .copied()
        .filter(|&q| w.province(q).unwrap().kind == crate::types::ProvinceKind::Land)
        .collect()
}

fn hierarchy_owner(w: &World, province: ProvinceId) -> u16 {
    w.build_hierarchy_lut()[usize::from(province.0) * 4 + 1]
}

fn primary_rgba(w: &World, province: ProvinceId) -> [u8; 4] {
    let lut = w.build_primary_lut(MapMode::Country);
    let i = usize::from(province.0) * 4;
    [lut[i], lut[i + 1], lut[i + 2], lut[i + 3]]
}

#[test]
fn partial_cession_inside_chubu_moves_only_those_provinces() {
    let base = prototype();
    let (cjp, ejp) = (tag(&base, "CJP"), tag(&base, "EJP"));
    let chubu = state_of(&base, "中部");
    assert_eq!(land_of(&base, chubu).len(), 10, "中部は 10 県で 1 ステート");
    let (niigata, nagano, toyama) = (prov(&base, "新潟県"), prov(&base, "長野県"), prov(&base, "富山県"));
    let asset_hash = base.asset_data_hash();

    let mut w = base.clone();
    // 編成の検査で資源不足にならないように。
    for r in [cjp, ejp] {
        w.stockpiles[usize::from(r.0)] = crate::fixed::Fixed::from_int(200);
    }
    war(&mut w, ejp, cjp);
    occupy(&mut w, niigata.0, ejp);
    occupy(&mut w, nagano.0, ejp);
    // 事前の見込み (GUI の「占領地で講和 (N 県)」)。
    let plan = w.peace_cessions(cjp, ejp);
    assert_eq!(
        plan,
        [
            Cession { province: niigata, from: cjp, to: ejp },
            Cession { province: nagano, from: cjp, to: ejp },
        ]
    );
    let mut white = w.clone();
    peace(&mut white, cjp, ejp, PeaceTerms::White);
    let ev = peace(&mut w, cjp, ejp, PeaceTerms::CedeOccupied);

    // その県だけ所有が移る。残りの県とステートは元のまま。
    assert_eq!(owner_events(&ev), [(niigata, cjp, ejp), (nagano, cjp, ejp)]);
    assert!(!ev.iter().any(|e| matches!(e, WorldEvent::StateOwnerChanged { .. })), "{ev:?}");
    let at = |e: &WorldEvent| matches!(e, WorldEvent::WarEnded { .. });
    let first_owner = |e: &WorldEvent| matches!(e, WorldEvent::ProvinceOwnerChanged { .. });
    assert!(position(&ev, at) < position(&ev, first_owner));
    assert_eq!(w.province_owner(niigata), ejp);
    assert_eq!(w.province_owner(nagano), ejp);
    assert_eq!(w.province_owner(toyama), cjp);
    assert_eq!(w.state_owner(chubu), cjp);
    assert_eq!(w.owner_override(niigata), Some(ejp));
    assert_eq!(w.owner_override(toyama), None);
    assert_eq!(w.owner_overrides().len(), 2);
    assert_eq!(w.province(niigata).unwrap().controller, Some(ejp), "割譲した県の支配はそのまま");
    assert_eq!(white.province(niigata).unwrap().controller, Some(cjp), "白紙講和なら戻る");
    assert!(white.owner_overrides().is_empty());

    // 支配率・収入: 割譲した側の差は 2 県ぶん。
    let (sides, sides_white) = (w.side_land_counts(), white.side_land_counts());
    assert_eq!(sides[usize::from(ejp.0)], sides_white[usize::from(ejp.0)] + 2);
    assert_eq!(sides[usize::from(cjp.0)] + 2, sides_white[usize::from(cjp.0)]);
    assert!(w.daily_income(ejp) > white.daily_income(ejp));
    assert!(w.daily_income(cjp) < white.daily_income(cjp));

    // 募集できる県: 新しい所有者は割譲された県で編成でき、元の所有者はできない。
    assert!(w.check_recruit(ejp, niigata).is_ok());
    assert!(w.check_recruit(cjp, niigata).is_err());
    assert!(w.check_recruit(cjp, toyama).is_ok());
    assert!(white.check_recruit(ejp, niigata).is_err());

    // LUT: 国家モードの色・国境用の所有者の列・占領の印。
    assert_eq!(hierarchy_owner(&w, niigata), ejp.0);
    assert_eq!(hierarchy_owner(&w, toyama), cjp.0);
    let ejp_color = w.realm(ejp).unwrap().color;
    assert_eq!(primary_rgba(&w, niigata), [ejp_color[0], ejp_color[1], ejp_color[2], 0]);
    assert_ne!(primary_rgba(&w, toyama)[..3], ejp_color[..]);
    // 式も上書き込みの所有者を読む (`province.owner`)、ステートの所有者は変わらない。
    let b = Bindings { province: Some(niigata), ..Bindings::default() };
    assert_eq!(w.eval_expr("province.owner", b).unwrap(), Value::Realm(ejp));

    // ハッシュ: アセットの data_hash は変わらず、所有の上書きは状態に入る。
    assert_eq!(w.asset_data_hash(), asset_hash);
    assert_ne!(w.data_hash(), white.data_hash());
    assert!(w.to_save().to_json_pretty().contains("\"owner_overrides\""));
    assert!(!white.to_save().to_json_pretty().contains("\"owner_overrides\""));
}

#[test]
fn full_cession_moves_the_state_and_clears_overrides() {
    let mut w = prototype();
    let (cjp, ejp) = (tag(&w, "CJP"), tag(&w, "EJP"));
    let tohoku = state_of(&w, "東北");
    let lands = land_of(&w, tohoku);
    assert!(lands.len() > 1);
    war(&mut w, cjp, ejp);
    for &q in &lands {
        occupy(&mut w, q.0, cjp);
    }
    let ev = peace(&mut w, ejp, cjp, PeaceTerms::CedeOccupied);
    let expected: Vec<_> = lands.iter().map(|&q| (q, ejp, cjp)).collect();
    assert_eq!(owner_events(&ev), expected);
    let moved = ev
        .iter()
        .filter(|e| matches!(e, WorldEvent::StateOwnerChanged { .. }))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        moved,
        [WorldEvent::StateOwnerChanged { state: tohoku, old_owner: ejp, new_owner: cjp }]
    );
    // 県の所有イベントの後に、ステートの移動が並ぶ。
    let last_owner = ev.iter().rposition(|e| matches!(e, WorldEvent::ProvinceOwnerChanged { .. })).unwrap();
    assert!(last_owner < position(&ev, |e| matches!(e, WorldEvent::StateOwnerChanged { .. })));
    assert_eq!(w.state_owner(tohoku), cjp);
    assert!(w.owner_overrides().is_empty(), "ステートへ移したら上書きは消える");
    assert!(lands.iter().all(|&q| w.province_owner(q) == cjp));
}

#[test]
fn ceding_back_clears_the_override_and_a_ceded_state_can_be_split_again() {
    let mut w = strip();
    war(&mut w, AAA, BBB);
    occupy(&mut w, 2, BBB);
    peace(&mut w, AAA, BBB, PeaceTerms::CedeOccupied);
    assert_eq!(w.owner_override(p(2)), Some(BBB));

    // 取り返して割譲し直すと上書きは消える (ステートの所有者と同じになるので)。
    war(&mut w, AAA, BBB);
    occupy(&mut w, 2, AAA);
    let ev = peace(&mut w, BBB, AAA, PeaceTerms::CedeOccupied);
    assert_eq!(owner_events(&ev), [(p(2), BBB, AAA)]);
    assert!(w.owner_overrides().is_empty());
    assert_eq!(w.province_owner(p(2)), AAA);
    assert!(!w.to_save().to_json_pretty().contains("\"owner_overrides\""));

    // ステートごと移った後で 1 県を取り返して割譲すると、移った先のステートに上書きが付く。
    war(&mut w, AAA, BBB);
    for q in 1..=3 {
        occupy(&mut w, q, BBB);
    }
    peace(&mut w, AAA, BBB, PeaceTerms::CedeOccupied);
    assert_eq!(w.state_owner(StateId(1)), BBB);
    war(&mut w, AAA, BBB);
    occupy(&mut w, 1, AAA);
    peace(&mut w, AAA, BBB, PeaceTerms::CedeOccupied);
    assert_eq!(w.owner_overrides().iter().collect::<Vec<_>>(), [(&p(1), &AAA)]);
    assert_eq!(w.province_owner(p(1)), AAA);
    assert_eq!(w.province_owner(p(2)), BBB);
}

#[test]
fn cession_is_both_ways_and_leaves_third_parties_alone() {
    let mut w = strip();
    war(&mut w, AAA, BBB);
    war(&mut w, AAA, CCC);
    occupy(&mut w, 3, BBB); // AAA 領を BBB が占領
    occupy(&mut w, 4, AAA); // BBB 領を AAA が占領
    occupy(&mut w, 2, CCC); // AAA 領を第三国 CCC が占領 (この講和とは無関係)
    let ev = peace(&mut w, AAA, BBB, PeaceTerms::CedeOccupied);
    assert_eq!(owner_events(&ev), [(p(3), AAA, BBB), (p(4), BBB, AAA)]);
    assert_eq!(w.province_owner(p(2)), AAA);
    assert_eq!(w.province(p(2)).unwrap().controller, Some(CCC), "第三国の占領は残る");
    assert!(w.at_war(AAA, CCC));
}

#[test]
fn white_peace_and_wars_without_cession_keep_the_m5a_state() {
    // 割譲を使わない講和は所有を変えず、上書きも停戦も持たない (ハッシュとセーブの形が M5a と同じ)。
    let mut w = strip();
    war(&mut w, AAA, BBB);
    occupy(&mut w, 3, BBB);
    let ev = peace(&mut w, AAA, BBB, PeaceTerms::White);
    assert!(owner_events(&ev).is_empty());
    assert!(w.owner_overrides().is_empty() && w.truces().is_empty());
    let json = w.to_save().to_json_pretty();
    assert!(!json.contains("owner_overrides") && !json.contains("truces"), "{json}");
    // リプレイの JSON も既定の条件は書かない。
    let cmd = SimCommand::MakePeace { a: AAA, b: BBB, terms: PeaceTerms::White };
    assert_eq!(serde_json::to_string(&cmd).unwrap(), r#"{"kind":"make_peace","a":1,"b":2}"#);
    let cede: SimCommand =
        serde_json::from_str(r#"{"kind":"make_peace","a":1,"b":2,"terms":"cede_occupied"}"#).unwrap();
    assert_eq!(cede, SimCommand::MakePeace { a: AAA, b: BBB, terms: PeaceTerms::CedeOccupied });
}

#[test]
fn set_owner_and_annex_respect_overrides() {
    let mut w = strip();
    war(&mut w, AAA, BBB);
    occupy(&mut w, 2, BBB);
    peace(&mut w, AAA, BBB, PeaceTerms::CedeOccupied);
    assert_eq!(w.owner_override(p(2)), Some(BBB));

    // SetOwner: 上書きの県は所有者も支配も連動しない。新しい所有者と同じ上書きは消える。
    let mut x = w.clone();
    apply(&mut x, SimCommand::SetOwner { state: StateId(1), realm: CCC });
    assert_eq!(x.province_owner(p(2)), BBB);
    assert_eq!(x.province(p(2)).unwrap().controller, Some(BBB));
    assert_eq!(x.province(p(1)).unwrap().controller, Some(CCC));
    apply(&mut x, SimCommand::SetOwner { state: StateId(1), realm: BBB });
    assert!(x.owner_overrides().is_empty());

    // Annex: 被併合国が割譲で得た県も移る (ProvinceOwnerChanged)。併合した側のステートなら上書きは消える。
    let mut y = w.clone();
    let ev = apply(&mut y, SimCommand::Annex { target: BBB, by: CCC });
    assert_eq!(owner_events(&ev), [(p(2), BBB, CCC)]);
    let annexed = position(&ev, |e| matches!(e, WorldEvent::RealmAnnexed { .. }));
    assert!(annexed < position(&ev, |e| matches!(e, WorldEvent::ProvinceOwnerChanged { .. })));
    assert_eq!(y.province_owner(p(2)), CCC);
    assert_eq!(y.province(p(2)).unwrap().controller, Some(CCC));
    let mut z = w.clone();
    let ev = apply(&mut z, SimCommand::Annex { target: BBB, by: AAA });
    assert_eq!(owner_events(&ev), [(p(2), BBB, AAA)]);
    assert!(z.owner_overrides().is_empty());
    assert_eq!(z.province_owner(p(2)), AAA);
}

// ---- 首都は割譲できない ----

const CAPITAL_SCENARIO: &str = r#"{ "rules": { "unit_speed": 500, "combat_damage_rate": 0,
    "capital_tag": "capital", "truce_days": 30 } }"#;

const CAPITAL_PROVINCES: &str = r#"{"sea_rgb":[0,0,255],"provinces":[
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

const CAPITAL_MODIFIERS: &str = r#"{
  "modifiers": [
    { "id": "capital_lost", "effects": [ { "target": "unit_attack", "mult": -0.5 } ] },
    { "id": "gained_land", "effects": [ { "target": "unit_defense", "mult": 0.1 } ] },
    { "id": "lost_land", "effects": [ { "target": "unit_defense", "mult": -0.1 } ] }
  ]
}"#;

/// 首都陥落で `capital_lost` を付け、奪還で外す (M5a のデータだけの書き方)。県の所有の変化でも印を付ける。
const CAPITAL_EVENTS: &str = r#"{ "on_actions": {
  "on_province_controller_changed": [
    { "effect": "if",
      "limit": "province.tag.capital and province.owner == realm and province.controller != realm",
      "then": [ { "effect": "add_modifier", "id": "capital_lost", "days": 90 } ] },
    { "effect": "if",
      "limit": "province.tag.capital and province.owner == realm and province.controller == realm",
      "then": [ { "effect": "remove_modifier", "id": "capital_lost" } ] }
  ],
  "on_province_owner_changed": [
    { "effect": "if", "limit": "province.owner == realm",
      "then": [ { "effect": "add_modifier", "id": "gained_land" } ],
      "else": [ { "effect": "add_modifier", "id": "lost_land" } ] }
  ]
} }"#;

fn capital_dir(events: &str) -> TempDir {
    let dir = write_strip(Some(CAPITAL_SCENARIO), None);
    std::fs::write(dir.join("data/provinces.json"), CAPITAL_PROVINCES).unwrap();
    std::fs::write(dir.join("data/modifiers.json"), CAPITAL_MODIFIERS).unwrap();
    std::fs::write(dir.join("data/events.json"), events).unwrap();
    dir
}

fn capital_world() -> World {
    World::load_from_dir(capital_dir(CAPITAL_EVENTS)).unwrap_or_else(|e| panic!("{e}"))
}

fn has_modifier(w: &World, realm: RealmId, id: &str) -> bool {
    let b = Bindings { realm: Some(realm), ..Bindings::default() };
    w.eval_expr(&format!("realm.has_modifier.{id}"), b).unwrap() == Value::Bool(true)
}

#[test]
fn the_capital_cannot_be_ceded_and_its_return_lifts_the_debuff() {
    let mut w = capital_world();
    war(&mut w, AAA, BBB);
    occupy(&mut w, 4, AAA); // BBB の本来の首都
    occupy(&mut w, 5, AAA);
    assert!(has_modifier(&w, BBB, "capital_lost"));
    assert_eq!(w.temporary_capital(BBB), Some(p(6)));
    assert!(w.is_uncedable(p(4)) && !w.is_uncedable(p(5)));
    assert_eq!(w.peace_cessions(AAA, BBB), [Cession { province: p(5), from: BBB, to: AAA }]);

    let ev = peace(&mut w, BBB, AAA, PeaceTerms::CedeOccupied);
    // 首都は元の所有者の支配に戻り、首都でない県だけが割譲される。
    assert_eq!(owner_events(&ev), [(p(5), BBB, AAA)]);
    assert_eq!(w.province_owner(p(4)), BBB);
    assert_eq!(w.province(p(4)).unwrap().controller, Some(BBB));
    assert_eq!(w.province_owner(p(5)), AAA);
    assert!(!has_modifier(&w, BBB, "capital_lost"), "奪還と同じく首都陥落の修正値が外れる");
    assert_eq!(w.temporary_capital(BBB), None, "本来の首都が戻ったので臨時首都は消える");
    // on_province_owner_changed: 旧所有者 → 新所有者。
    assert!(has_modifier(&w, AAA, "gained_land") && has_modifier(&w, BBB, "lost_land"));
    assert!(!has_modifier(&w, AAA, "lost_land") && !has_modifier(&w, BBB, "gained_land"));

    // イベント順: WarEnded → 割譲 → 首都の返還 → 臨時首都の消滅 → on_actions の効果。
    let ended = position(&ev, |e| matches!(e, WorldEvent::WarEnded { .. }));
    let ceded = position(&ev, |e| matches!(e, WorldEvent::ProvinceOwnerChanged { .. }));
    let returned = position(&ev, |e| {
        matches!(e, WorldEvent::ProvinceControllerChanged { province, .. } if *province == p(4))
    });
    let temp = position(&ev, |e| {
        matches!(e, WorldEvent::TemporaryCapitalChanged { realm, from: Some(_), to: None } if *realm == BBB)
    });
    let lifted = position(&ev, |e| matches!(e, WorldEvent::ModifierRemoved { realm, .. } if *realm == BBB));
    assert!(ended < ceded && ceded < returned && returned < temp && temp < lifted, "{ev:?}");
}

#[test]
fn a_temporary_capital_is_never_ceded_and_the_owner_change_refreshes_it() {
    let mut w = capital_world();
    war(&mut w, AAA, BBB);
    occupy(&mut w, 4, AAA);
    assert_eq!(w.temporary_capital(BBB), Some(p(5)));
    // 臨時首都 (P5) は BBB が支配しているので割譲の対象にならない。
    assert!(w.peace_cessions(AAA, BBB).is_empty());
    // AAA 側の県を BBB が持っていれば、割譲で AAA の臨時首都の候補が変わる。
    occupy(&mut w, 1, BBB); // AAA の首都
    assert_eq!(w.temporary_capital(AAA), Some(p(2)));
    occupy(&mut w, 2, BBB);
    assert_eq!(w.temporary_capital(AAA), Some(p(3)));
    occupy(&mut w, 2, AAA);
    assert_eq!(w.temporary_capital(AAA), Some(p(2)));
    let ev = peace(&mut w, AAA, BBB, PeaceTerms::CedeOccupied);
    assert!(owner_events(&ev).is_empty(), "首都どうしは割譲されない: {ev:?}");
    assert!(w.temporary_capitals().is_empty());
}

// ---- 停戦 ----

#[test]
fn truce_blocks_declarations_until_it_expires() {
    let mut w = capital_world();
    war(&mut w, AAA, BBB);
    peace(&mut w, AAA, BBB, PeaceTerms::White);
    assert_eq!(w.truce_until(BBB, AAA), Some(30));
    let err = w.apply_command(SimCommand::DeclareWar { a: BBB, b: AAA }).unwrap_err();
    assert!(matches!(err, CommandError::Truce { a: AAA, b: BBB, until_day: 30 }), "{err}");
    // 他の組は宣戦できる。
    war(&mut w, AAA, CCC);
    // 29 日目まではまだ停戦中、30 日目の日次処理で明ける。
    w.step_n((29 * DAY) as u32).unwrap();
    assert!(w.apply_command(SimCommand::DeclareWar { a: AAA, b: BBB }).is_err());
    w.step_n(DAY as u32).unwrap();
    assert_eq!(w.truce_until(AAA, BBB), None);
    assert!(w.truces().is_empty(), "明けた停戦は外す");
    war(&mut w, AAA, BBB);

    // 割譲講和でも停戦になる。truce_days が無いシナリオでは停戦は無い。
    let mut x = strip();
    war(&mut x, AAA, BBB);
    peace(&mut x, AAA, BBB, PeaceTerms::CedeOccupied);
    assert!(x.truces().is_empty());
    war(&mut x, AAA, BBB);
}

#[test]
fn ai_does_not_pick_a_truce_partner() {
    let scenario = r#"{ "rules": { "unit_speed": 500, "ai_declare_war": true, "ai_war_strength_ratio": 0.1,
        "truce_days": 5 } }"#;
    let units = r#"[{"owner":"AAA","province":1},{"owner":"AAA","province":2},{"owner":"BBB","province":5},
        {"owner":"CCC","province":7},{"owner":"DDD","province":8}]"#;
    let mut w = World::load_from_dir(write_strip(Some(scenario), Some(units))).unwrap();
    war(&mut w, AAA, BBB);
    peace(&mut w, AAA, BBB, PeaceTerms::White);
    apply(&mut w, SimCommand::SetRealmAi { realm: AAA, enabled: true });
    let mut events = Vec::new();
    for _ in 0..3 {
        events.extend(w.step_n(DAY as u32).unwrap());
    }
    assert!(!events.iter().any(|e| matches!(e, WorldEvent::AiCommandFailed { .. })), "{events:?}");
    assert!(!w.at_war(AAA, BBB), "停戦中の相手には宣戦しない");
    // 停戦が明けたら候補に戻る。
    for _ in 0..4 {
        events.extend(w.step_n(DAY as u32).unwrap());
    }
    assert!(w.at_war(AAA, BBB));
}

// ---- コンソールとスクリプト ----

#[test]
fn console_peace_takes_optional_terms() {
    let w = strip();
    let parse = |line: &str| parse_console_line(&w, line);
    let cmd = |terms| ConsoleAction::Sim(SimCommand::MakePeace { a: AAA, b: BBB, terms });
    assert_eq!(parse("peace AAA BBB").unwrap(), cmd(PeaceTerms::White));
    assert_eq!(parse("peace aaa bbb cede").unwrap(), cmd(PeaceTerms::CedeOccupied));
    assert_eq!(parse("peace AAA BBB white").unwrap(), cmd(PeaceTerms::White));
    assert!(parse("peace AAA BBB annex").is_err());
    assert!(parse("peace AAA BBB cede x").is_err());
}

#[test]
fn scripted_make_peace_can_cede() {
    // 新しい支配者が、その県の所有者と割譲講和する。
    let events = r#"{ "on_actions": { "on_province_controller_changed": [
      { "effect": "if", "limit": "province.controller == realm and province.owner != realm",
        "then": [ { "effect": "make_peace", "target": "province.owner", "terms": "cede_occupied" } ] }
    ] } }"#;
    let mut w = World::load_from_dir(capital_dir(events)).unwrap_or_else(|e| panic!("{e}"));
    war(&mut w, AAA, BBB);
    let ev = apply(&mut w, SimCommand::SetController { province: p(5), realm: AAA });
    assert_eq!(owner_events(&ev), [(p(5), BBB, AAA)]);
    assert!(!w.at_war(AAA, BBB));
    assert_eq!(w.truce_until(AAA, BBB), Some(30));
    // terms を省略すると白紙講和 (既存のデータと同じ)。
    let white = r#"{ "on_actions": { "on_province_controller_changed": [
      { "effect": "if", "limit": "province.controller == realm and province.owner != realm",
        "then": [ { "effect": "make_peace", "target": "province.owner" } ] }
    ] } }"#;
    let mut w = World::load_from_dir(capital_dir(white)).unwrap_or_else(|e| panic!("{e}"));
    war(&mut w, AAA, BBB);
    let ev = apply(&mut w, SimCommand::SetController { province: p(5), realm: AAA });
    assert!(owner_events(&ev).is_empty());
    assert_eq!(w.province(p(5)).unwrap().controller, Some(BBB));
}

// ---- セーブ ----

#[test]
fn overrides_and_truces_survive_save_load() {
    let base = {
        let scenario = r#"{ "rules": { "unit_speed": 500, "truce_days": 2 } }"#;
        let units = r#"[{"owner":"AAA","province":1},{"owner":"BBB","province":5}]"#;
        World::load_from_dir(write_strip(Some(scenario), Some(units))).unwrap()
    };
    let setup = |w: &mut World| {
        war(w, AAA, BBB);
        occupy(w, 3, BBB);
        peace(w, AAA, BBB, PeaceTerms::CedeOccupied);
        // 割譲された県へ部隊を動かす (所有が経路に効く)。
        let u = w.units().last().unwrap().id;
        apply(w, SimCommand::MoveUnit { unit: u, to: p(3) });
    };
    // 停戦 (2 日) が継続区間の中で明ける。
    assert_save_load_trajectory_eq(&base, setup, 30, 2 * DAY);

    let mut w = base.clone();
    setup(&mut w);
    let mut moved = w.clone();
    moved.step_n(30).unwrap();
    assert_eq!(moved.units().last().unwrap().location, p(3), "割譲された自領へ入れる");
    let save = w.to_save();
    assert_eq!(save.save_format_version, SAVE_FORMAT_VERSION);
    assert_eq!(SAVE_FORMAT_VERSION, 8);
    assert_eq!(save.owner_overrides.len(), 1);
    assert_eq!(save.truces.len(), 1);
    let text = save.to_json_pretty();
    assert!(text.contains(r#""until_day": 2"#), "{text}");

    let edit = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
        f(&mut v);
        base.clone().apply_save(&WorldSave::from_json(&v.to_string()).unwrap()).unwrap_err()
    };
    // v7 のセーブに上書き・停戦があるのは不正。
    let err = edit(&|v| v["save_format_version"] = 7.into());
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    // 正規化されていない上書き (ステートの所有者と同じ) は拒否する。
    let err = edit(&|v| v["owner_overrides"][0]["owner"] = 1.into());
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    // 陸地でない県・無所属は拒否する。
    let err = edit(&|v| v["owner_overrides"][0]["province"] = 9.into());
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    let err = edit(&|v| v["owner_overrides"][0]["owner"] = 0.into());
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    // 明けた・逆順の停戦は拒否する。
    let err = edit(&|v| v["truces"][0]["until_day"] = 0.into());
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    let err = edit(&|v| {
        v["truces"][0]["a"] = 2.into();
        v["truces"][0]["b"] = 1.into();
    });
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    // ステート全体の上書きも正規化されていない。
    let mut full = base.clone();
    let mut v: serde_json::Value = serde_json::from_str(&full.to_save().to_json_pretty()).unwrap();
    v["owner_overrides"] = serde_json::json!([{ "province": 7, "owner": 4 }]);
    let err = full.apply_save(&WorldSave::from_json(&v.to_string()).unwrap()).unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
}

#[test]
fn v7_saves_load_without_overrides_or_truces() {
    let w = strip_with(r#"{ "rules": { "unit_speed": 500, "truce_days": 10 } }"#);
    let mut v: serde_json::Value = serde_json::from_str(&w.to_save().to_json_pretty()).unwrap();
    assert!(v.get("owner_overrides").is_none() && v.get("truces").is_none());
    v["save_format_version"] = 7.into();
    let mut loaded = w.clone();
    loaded.step();
    loaded.apply_save(&WorldSave::from_json(&v.to_string()).unwrap()).unwrap();
    assert_eq!(loaded.state_hash(), w.state_hash());
    assert!(loaded.owner_overrides().is_empty() && loaded.truces().is_empty());
}

#[test]
fn state_hash_changes_only_when_overrides_or_truces_exist() {
    let w = strip_with(r#"{ "rules": { "unit_speed": 500, "truce_days": 10 } }"#);
    // 停戦だけ: 割譲なしの講和でも停戦は状態に入る。
    let mut a = w.clone();
    let mut b = w.clone();
    war(&mut a, AAA, BBB);
    war(&mut b, AAA, BBB);
    peace(&mut a, AAA, BBB, PeaceTerms::White);
    peace(&mut b, AAA, BBB, PeaceTerms::White);
    assert_eq!(a.state_hash(), b.state_hash());
    b.truces.clear();
    assert_ne!(a.state_hash(), b.state_hash());
    // 上書きだけ。
    let mut c = w.clone();
    let before = c.state_hash();
    c.owner_overrides.insert(p(2), DDD);
    assert_ne!(c.state_hash(), before);
    c.owner_overrides.clear();
    assert_eq!(c.state_hash(), before);
}

#[test]
fn shipped_asset_hashes_are_unchanged() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let hash = |dir: &Path| crate::replay::format_hash(World::load_from_dir(dir).unwrap().data_hash());
    assert_eq!(hash(&root), "0x412409b7a4d549b9");
    assert_eq!(hash(&root.join("examples/fictional_continent")), "0xb1a464a88c0645b6");
}
