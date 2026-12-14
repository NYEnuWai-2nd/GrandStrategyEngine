//! M4b-2 (イベント・ディシジョン・AI の選択重み) の単体テスト。`units_tests.rs` の帯状マップを使う。
//!
//! ```text
//! P1 P2 P3 | P4 P5 P6 | P7 | P8   (AAA | BBB | CCC | DDD)
//! ```

use crate::command::SimCommand;
use crate::console_parser::{parse_console_line, ConsoleAction};
use crate::fixed::Fixed;
use crate::replay::{ReplayLog, ReplayRecorder};
use crate::script::{ScopeKey, Value};
use crate::test_support::{assert_save_load_trajectory_eq, TempDir};
use crate::types::{CommandError, LoadError, RealmId, WorldEvent};
use crate::units::tests::{apply, p, write_strip, AAA, BBB};
use crate::world::World;

const DAY: u64 = 24;

fn f(n: i64) -> Fixed {
    Fixed::from_int(n)
}

fn fx(s: &str) -> Fixed {
    s.parse().unwrap()
}

const SCENARIO: &str = r#"{ "rules": { "unit_speed": 500, "initial_stockpile": 50, "recruit_cost": 10,
    "base_daily_income": 0, "province_daily_income": 0 },
  "ai_profiles": { "cautious": { "war_margin": 2 } } }"#;

const VARS: &str = r#"{ "variables": [
    { "name": "realm.morale", "type": "fixed", "default": 1, "min": 0, "max": 2 },
    { "name": "realm.founded", "type": "fixed", "access": "readonly" },
    { "name": "global.tension", "type": "fixed" } ] }"#;

const EVENTS: &str = r#"{
  "scripted_effects": {
    "cheer": [ { "effect": "set_variable", "variable": "realm.morale", "value": "realm.morale + 0.5" } ]
  },
  "decisions": [
    { "id": "tax", "name": "臨時徴税", "cost": 0, "cooldown_days": 10,
      "effects": [ { "effect": "add_resource", "amount": "20" } ],
      "ai_weight": "if(realm.resource.main < 60, 2, 0)" },
    { "id": "rally", "name": "鼓舞", "cost": 15, "once": true,
      "available": "realm.morale < 2",
      "effects": [ { "effect": "call", "name": "cheer" },
                   { "effect": "set_variable", "variable": "global.tension", "value": "global.tension + 1" } ],
      "ai_weight": "1", "ai_weight_by_profile": { "cautious": "5" } },
    { "id": "hidden", "name": "隠し", "visible": "realm.land_count > 100", "effects": [] }
  ],
  "events": [
    { "id": "harvest", "title": "豊作", "trigger": "realm.land_count >= 3", "timeout_days": 5,
      "options": [
        { "name": "蓄える", "effects": [ { "effect": "add_resource", "amount": "10" } ], "ai_weight": "1" },
        { "name": "祝う", "effects": [ { "effect": "call", "name": "cheer" } ], "ai_weight": "3" } ] },
    { "id": "news", "title": "知らせ",
      "options": [ { "name": "了解" } ] }
  ]
}"#;

fn dir_with(events: &str) -> TempDir {
    let dir = write_strip(Some(SCENARIO), None);
    std::fs::write(dir.join("data/variables.json"), VARS).unwrap();
    std::fs::write(dir.join("data/events.json"), events).unwrap();
    dir
}

fn load(events: &str) -> World {
    World::load_from_dir(dir_with(events)).unwrap_or_else(|e| panic!("{e}"))
}

fn world() -> World {
    load(EVENTS)
}

fn load_err(events: &str) -> String {
    match World::load_from_dir(dir_with(events)) {
        Err(LoadError::Script { errors, .. }) => errors.join("\n"),
        Err(e) => panic!("想定外のエラー: {e}"),
        Ok(_) => panic!("ロードに成功してしまった"),
    }
}

fn steps(w: &mut World, n: u64) -> Vec<WorldEvent> {
    let mut out = Vec::new();
    for _ in 0..n {
        out.extend(w.step());
    }
    out
}

fn decide(w: &mut World, realm: RealmId, id: &str) -> Result<Vec<WorldEvent>, CommandError> {
    w.apply_command(SimCommand::ExecuteDecision {
        realm,
        decision: id.to_string(),
    })
    .map(|r| r.events)
}

fn unavailable_reason(r: Result<Vec<WorldEvent>, CommandError>) -> String {
    match r {
        Err(CommandError::DecisionUnavailable { reason, .. }) => reason,
        other => panic!("DecisionUnavailable のはずが {other:?}"),
    }
}

fn morale(w: &World, r: RealmId) -> Value {
    let var = w.script().variable_index("realm.morale").unwrap();
    w.variable_value(var, ScopeKey::Realm(r)).unwrap()
}

// ---- ファイルが無いとき ----

#[test]
fn without_events_file_nothing_changes() {
    let mut a = World::load_from_dir(write_strip(Some(SCENARIO), None)).unwrap();
    assert!(!a.scripted().is_present());
    steps(&mut a, 3 * DAY);
    assert!(a.pending_events().is_empty());
    let json = a.to_save().to_json_pretty();
    assert!(
        !json.contains("pending_events") && !json.contains("decision_uses"),
        "{json}"
    );
}

#[test]
fn events_file_is_part_of_data_hash() {
    let a = world();
    let b = load(&EVENTS.replace("臨時徴税", "徴税"));
    let c = World::load_from_dir(write_strip(Some(SCENARIO), None)).unwrap();
    assert_ne!(a.data_hash(), b.data_hash());
    assert_ne!(a.data_hash(), c.data_hash());
}

// ---- 静的検証 ----

#[test]
fn static_validation_reports_errors() {
    let cases: &[(&str, &str)] = &[
        (
            r#"{"decisions":[{"id":"x","name":"x","available":"realm.nope > 1"}]}"#,
            "nope",
        ),
        (
            r#"{"decisions":[{"id":"x","name":"x","available":"realm.land_count"}]}"#,
            "bool 型の式",
        ),
        (
            r#"{"decisions":[{"id":"x","name":"x","effects":[{"effect":"set_variable","variable":"realm.founded","value":"1"}]}]}"#,
            "readwrite ではない",
        ),
        (
            r#"{"decisions":[{"id":"x","name":"x","effects":[{"effect":"set_variable","variable":"realm.morale","value":"true"}]}]}"#,
            "fixed 型の式",
        ),
        (
            r#"{"decisions":[{"id":"x","name":"x","effects":[{"effect":"fire_event","event":"nope"}]}]}"#,
            "イベント `nope`",
        ),
        (
            r#"{"decisions":[{"id":"x","name":"x","ai_weight_by_profile":{"zzz":"1"}}]}"#,
            "AI 方針 `zzz`",
        ),
        (r#"{"decisions":[{"id":"X","name":"x"}]}"#, "id `X`"),
        (
            r#"{"decisions":[{"id":"a","name":"x"},{"id":"a","name":"y"}]}"#,
            "重複",
        ),
        (
            r#"{"decisions":[{"id":"x","name":"x","cost":{"gold":1}}]}"#,
            "資源 `gold`",
        ),
        (
            r#"{"scripted_effects":{"a":[{"effect":"call","name":"b"}],"b":[{"effect":"call","name":"a"}]}}"#,
            "循環",
        ),
        (
            r#"{"events":[{"id":"e","title":"t","options":[]}]}"#,
            "options は 1 個以上",
        ),
        (
            r#"{"events":[{"id":"e","title":"t","chance_permille":1001,"options":[{"name":"o"}]}]}"#,
            "chance_permille",
        ),
        (
            r#"{"ai_conditions":{"zzz":{"declare_war":"true"}}}"#,
            "AI 方針 `zzz`",
        ),
        (
            r#"{"decisions":[{"id":"x","name":"x","effects":[{"effect":"spawn_units","unit_type":"tank"}]}]}"#,
            "部隊の種類 `tank`",
        ),
    ];
    for (json, want) in cases {
        let err = load_err(json);
        assert!(err.contains(want), "{json}\n→ {err}");
    }
    // 知らない効果の種類は JSON の読み込みで弾く。
    assert!(World::load_from_dir(dir_with(
        r#"{"decisions":[{"id":"x","name":"x","effects":[{"effect":"nuke"}]}]}"#
    ))
    .is_err());
}

// ---- 決定 ----

#[test]
fn decision_pays_cost_applies_effects_and_respects_once_and_cooldown() {
    let mut w = world();
    assert_eq!(w.stockpile(AAA), f(50));
    let ev = decide(&mut w, AAA, "rally").unwrap();
    assert!(
        ev.contains(&WorldEvent::DecisionTaken {
            realm: AAA,
            decision: "rally".into()
        }),
        "{ev:?}"
    );
    assert_eq!(w.stockpile(AAA), f(35));
    assert_eq!(morale(&w, AAA), Value::Fixed(fx("1.5")));
    // once: 2 回目はエラーで、状態は変わらない。
    let h = w.state_hash();
    assert!(unavailable_reason(decide(&mut w, AAA, "rally")).contains("実行済み"));
    assert_eq!(w.state_hash(), h);
    assert!(!w.decision_visible(AAA, 1));

    decide(&mut w, AAA, "tax").unwrap();
    assert_eq!(w.stockpile(AAA), f(55));
    let reason = unavailable_reason(decide(&mut w, AAA, "tax"));
    assert!(reason.contains("あと 10 日"), "{reason}");
    steps(&mut w, 10 * DAY);
    decide(&mut w, AAA, "tax").unwrap();
    // 55 + 豊作の期限切れ (選択肢 0 で +10) + 20。
    assert_eq!(w.stockpile(AAA), f(85));

    assert!(matches!(
        decide(&mut w, AAA, "nope"),
        Err(CommandError::UnknownDecision(_))
    ));
    assert!(unavailable_reason(decide(&mut w, AAA, "hidden")).contains("表示されない"));
}

#[test]
fn decision_cost_and_available_are_checked() {
    let mut w = world();
    w.add_stockpile(BBB, f(-45));
    let reason = unavailable_reason(decide(&mut w, BBB, "rally"));
    assert!(reason.contains("資源"), "{reason}");
    // available が偽 (morale が上限)。
    let var = w.script().variable_index("realm.morale").unwrap();
    w.variables
        .insert((var, ScopeKey::Realm(AAA)), Value::Fixed(f(2)));
    let reason = unavailable_reason(decide(&mut w, AAA, "rally"));
    assert!(reason.contains("条件"), "{reason}");
}

#[test]
fn failing_effect_is_skipped_and_reported() {
    let events = r#"{ "decisions": [ { "id": "boost", "name": "b", "effects": [
        { "effect": "set_variable", "variable": "realm.morale", "value": "realm.morale + 5" },
        { "effect": "add_resource", "amount": "1 / 0" },
        { "effect": "add_resource", "amount": "7" } ] } ] }"#;
    let mut w = load(events);
    let ev = decide(&mut w, AAA, "boost").unwrap();
    let failed = ev
        .iter()
        .filter(|e| matches!(e, WorldEvent::ScriptEffectFailed { .. }))
        .count();
    assert_eq!(failed, 2, "{ev:?}");
    assert_eq!(morale(&w, AAA), Value::Fixed(f(1)));
    assert_eq!(w.stockpile(AAA), f(57));
}

#[test]
fn unit_war_and_branch_effects() {
    let events = r#"{ "decisions": [ { "id": "go", "name": "g", "effects": [
        { "effect": "spawn_units", "count": 2 },
        { "effect": "declare_war", "target": "@BBB" },
        { "effect": "if", "limit": "at_war(realm, @BBB)",
          "then": [ { "effect": "add_resource", "amount": "-100" } ],
          "else": [ { "effect": "add_resource", "amount": "100" } ] } ] },
      { "id": "heal", "name": "h", "effects": [ { "effect": "reinforce_units", "amount": "30" } ] },
      { "id": "peace", "name": "p", "effects": [ { "effect": "make_peace", "target": "@BBB" } ] } ] }"#;
    let mut w = load(events);
    let ev = decide(&mut w, AAA, "go").unwrap();
    assert_eq!(
        ev.iter()
            .filter(|e| matches!(e, WorldEvent::UnitSpawned { .. }))
            .count(),
        2,
        "{ev:?}"
    );
    assert!(w
        .units()
        .iter()
        .all(|u| u.location == p(1) && u.owner == AAA));
    assert!(w.at_war(AAA, BBB));
    assert_eq!(w.stockpile(AAA), Fixed::ZERO, "0 未満にはならない");
    let ids: Vec<_> = w.units().iter().map(|u| u.id).collect();
    for &id in &ids {
        apply(
            &mut w,
            SimCommand::SetStrength {
                unit: id,
                strength: f(50),
            },
        );
    }
    decide(&mut w, AAA, "heal").unwrap();
    assert!(w.units().iter().all(|u| u.strength == f(80)));
    decide(&mut w, AAA, "peace").unwrap();
    assert!(!w.at_war(AAA, BBB));
    // 戦争していない相手とは講和できないので、効果は失敗として報告される。
    let ev = decide(&mut w, AAA, "peace").unwrap();
    assert!(
        ev.iter()
            .any(|e| matches!(e, WorldEvent::ScriptEffectFailed { .. })),
        "{ev:?}"
    );
}

// ---- イベント ----

fn fired(ev: &[WorldEvent]) -> Vec<(RealmId, String)> {
    ev.iter()
        .filter_map(|e| match e {
            WorldEvent::EventFired { realm, event, .. } => Some((*realm, event.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn event_fires_once_and_player_times_out_to_first_option() {
    let mut w = world();
    let ev = steps(&mut w, DAY);
    // AAA・BBB は陸 3 つ以上なので harvest が起きる (CCC・DDD は 1 つ)。
    assert_eq!(
        fired(&ev),
        vec![(AAA, "harvest".to_string()), (BBB, "harvest".to_string())]
    );
    assert_eq!(w.pending_events().len(), 2);
    // 期限 (5 日) まで保留のまま。
    steps(&mut w, 4 * DAY);
    assert_eq!(w.pending_events().len(), 2);
    let ev = steps(&mut w, DAY);
    assert!(
        ev.iter().any(|e| matches!(e,
            WorldEvent::EventOptionChosen { realm, option: 0, timeout: true, .. } if *realm == AAA)),
        "{ev:?}"
    );
    assert!(w.pending_events().is_empty());
    assert_eq!(w.stockpile(AAA), f(60));
    // once: 二度と起きない。
    let ev = steps(&mut w, 30 * DAY);
    assert!(fired(&ev).is_empty());
}

#[test]
fn player_chooses_option_with_command() {
    let mut w = world();
    steps(&mut w, DAY);
    let pending = w.pending_events()[0];
    assert_eq!(pending.realm, AAA);
    let err = w.apply_command(SimCommand::ChooseEventOption {
        realm: BBB,
        pending: pending.id,
        option: 1,
    });
    assert!(
        matches!(err, Err(CommandError::PendingEventNotOwned { .. })),
        "{err:?}"
    );
    let err = w.apply_command(SimCommand::ChooseEventOption {
        realm: AAA,
        pending: pending.id,
        option: 2,
    });
    assert!(
        matches!(err, Err(CommandError::UnknownEventOption { .. })),
        "{err:?}"
    );
    apply(
        &mut w,
        SimCommand::ChooseEventOption {
            realm: AAA,
            pending: pending.id,
            option: 1,
        },
    );
    assert_eq!(morale(&w, AAA), Value::Fixed(fx("1.5")));
    let err = w.apply_command(SimCommand::ChooseEventOption {
        realm: AAA,
        pending: pending.id,
        option: 1,
    });
    assert!(
        matches!(err, Err(CommandError::UnknownPendingEvent(_))),
        "{err:?}"
    );
}

#[test]
fn fire_event_effect_queues_event() {
    let events = r#"{ "decisions": [ { "id": "ask", "name": "a",
        "effects": [ { "effect": "fire_event", "event": "news" } ] } ],
      "events": [ { "id": "news", "title": "知らせ", "options": [ { "name": "了解" } ] } ] }"#;
    let mut w = load(events);
    let ev = decide(&mut w, AAA, "ask").unwrap();
    assert_eq!(fired(&ev), vec![(AAA, "news".to_string())]);
    assert_eq!(w.pending_events().len(), 1);
}

#[test]
fn chance_and_cooldown_are_deterministic() {
    let events = r#"{ "events": [ { "id": "rain", "title": "雨", "trigger": "true", "once": false,
        "cooldown_days": 3, "chance_permille": 400, "timeout_days": 0,
        "options": [ { "name": "o" } ] } ] }"#;
    let run = || {
        let mut w = load(events);
        let ev = steps(&mut w, 60 * DAY);
        (fired(&ev).len(), w.state_hash())
    };
    let (n1, h1) = run();
    let (n2, h2) = run();
    assert_eq!((n1, h1), (n2, h2));
    // 4 陣営 × 60 日。cooldown 3 日で多くて 20 回ずつ、確率 0.4 なので 0 にも最大にもならない。
    assert!(n1 > 10 && n1 < 80, "{n1}");
}

// ---- AI ----

#[test]
fn ai_chooses_by_weight_and_traces_reasons() {
    let mut w = world();
    apply(
        &mut w,
        SimCommand::SetRealmAi {
            realm: AAA,
            enabled: true,
        },
    );
    w.set_ai_trace(true);
    let ev = steps(&mut w, DAY);
    // イベント: 重み 3 の「祝う」を選ぶ。
    assert!(
        ev.iter().any(|e| matches!(e,
            WorldEvent::EventOptionChosen { realm, option: 1, timeout: false, .. } if *realm == AAA)),
        "{ev:?}"
    );
    // 決定: tax は資源 < 60 で重み 2、rally は 1 → tax。
    assert!(
        ev.contains(&WorldEvent::DecisionTaken {
            realm: AAA,
            decision: "tax".into()
        }),
        "{ev:?}"
    );
    let trace = w.take_ai_trace();
    let entry = trace.iter().find(|e| e.realm == "AAA").unwrap();
    let kinds: Vec<_> = entry
        .choices
        .iter()
        .map(|c| (c.kind, c.chosen.clone()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("event", Some("祝う".into())),
            ("decision", Some("tax".into()))
        ]
    );
    let json = serde_json::to_string(entry).unwrap();
    assert!(
        json.contains("\"choices\"") && json.contains("rally"),
        "{json}"
    );
    // 翌日: tax は cooldown、rally (重み 1) を選ぶ。
    let ev = steps(&mut w, DAY);
    assert!(
        ev.contains(&WorldEvent::DecisionTaken {
            realm: AAA,
            decision: "rally".into()
        }),
        "{ev:?}"
    );
    // プレイヤーの陣営 BBB の保留は AI が選ばない。
    assert!(w.pending_events().iter().any(|p| p.realm == BBB));
}

#[test]
fn ai_weight_by_profile_overrides_base() {
    let dir = dir_with(EVENTS);
    let realms = std::fs::read_to_string(dir.join("data/realms.json"))
        .unwrap()
        .replace(
            r#""color":[200,0,0]}"#,
            r#""color":[200,0,0],"ai":true,"ai_profile":"cautious"}"#,
        );
    std::fs::write(dir.join("data/realms.json"), realms).unwrap();
    let mut w = World::load_from_dir(&dir).unwrap();
    let ev = steps(&mut w, DAY);
    // cautious では rally の重みが 5 で tax (2) より大きい。
    assert!(
        ev.contains(&WorldEvent::DecisionTaken {
            realm: AAA,
            decision: "rally".into()
        }),
        "{ev:?}"
    );
}

#[test]
fn ai_conditions_block_war_and_recruit() {
    let units = r#"[{"owner":"AAA","province":3},{"owner":"AAA","province":3},{"owner":"AAA","province":2}]"#;
    let mk = |cond: &str| {
        let scenario = SCENARIO.replace(
            "\"unit_speed\": 500,",
            "\"unit_speed\": 500, \"ai_declare_war\": true,",
        );
        let dir = write_strip(Some(&scenario), Some(units));
        std::fs::write(dir.join("data/variables.json"), VARS).unwrap();
        std::fs::write(
            dir.join("data/events.json"),
            format!(r#"{{ "ai_conditions": {{ "default": {cond} }} }}"#),
        )
        .unwrap();
        let mut w = World::load_from_dir(&dir).unwrap();
        apply(
            &mut w,
            SimCommand::SetRealmAi {
                realm: AAA,
                enabled: true,
            },
        );
        w.set_ai_trace(true);
        w
    };
    let mut free = mk(r#"{ "declare_war": "true" }"#);
    let mut blocked = mk(r#"{ "declare_war": "realm.resource.main > 1000", "recruit": "false" }"#);
    steps(&mut free, DAY);
    steps(&mut blocked, DAY);
    assert!(
        free.at_war(AAA, BBB),
        "条件が真なら AI は弱い隣国に宣戦する"
    );
    assert!(!blocked.at_war(AAA, BBB));
    let t = blocked.take_ai_trace();
    let e = t.iter().find(|e| e.realm == "AAA").unwrap();
    assert_eq!(e.war.as_ref().unwrap().condition, Some(false));
    assert_eq!(e.recruit.reason, "condition");
    assert_eq!(blocked.units().len(), 3);
}

// ---- セーブ・リプレイ ----

#[test]
fn save_load_keeps_pending_events_and_decision_state() {
    let mut w = world();
    apply(
        &mut w,
        SimCommand::SetRealmAi {
            realm: BBB,
            enabled: true,
        },
    );
    decide(&mut w, AAA, "tax").unwrap();
    steps(&mut w, DAY);
    assert!(!w.pending_events().is_empty());
    let json = w.to_save().to_json_pretty();
    assert!(
        json.contains("\"pending_events\"") && json.contains("\"decision_uses\""),
        "{json}"
    );
    let mut fresh = world();
    fresh
        .apply_save(&crate::save::WorldSave::from_json(&json).unwrap())
        .unwrap();
    assert_eq!(fresh.state_hash(), w.state_hash());
    assert_eq!(fresh.pending_events(), w.pending_events());
    // 保留を 1 つ消すとハッシュが変わる。
    let mut x = w.clone();
    x.pending_events.pop();
    assert_ne!(x.state_hash(), w.state_hash());
    // 途中セーブ → ロード → 継続が、止めずに進めたものと一致する。
    let base = world();
    assert_save_load_trajectory_eq(
        &base,
        |w| {
            w.apply_command(SimCommand::SetRealmAi {
                realm: BBB,
                enabled: true,
            })
            .unwrap();
            w.apply_command(SimCommand::ExecuteDecision {
                realm: AAA,
                decision: "tax".into(),
            })
            .unwrap();
        },
        DAY * 2 + 5,
        DAY * 20,
    );
}

#[test]
fn save_rejects_unknown_ids() {
    let mut w = world();
    steps(&mut w, DAY);
    let mut save = w.to_save();
    save.pending_events[0].event = "nope".into();
    assert!(world().apply_save(&save).is_err());
}

#[test]
fn replay_with_decisions_reproduces_state_hash() {
    let mut w = world();
    let mut rec = ReplayRecorder::start(&mut w, 7);
    rec.apply(
        &mut w,
        SimCommand::SetRealmAi {
            realm: BBB,
            enabled: true,
        },
    )
    .unwrap();
    rec.apply(
        &mut w,
        SimCommand::ExecuteDecision {
            realm: AAA,
            decision: "rally".into(),
        },
    )
    .unwrap();
    steps(&mut w, DAY);
    let pending = w
        .pending_events()
        .iter()
        .find(|p| p.realm == AAA)
        .unwrap()
        .id;
    rec.apply(
        &mut w,
        SimCommand::ChooseEventOption {
            realm: AAA,
            pending,
            option: 0,
        },
    )
    .unwrap();
    steps(&mut w, 15 * DAY);
    let log = rec.finish(&w);
    let mut again = world();
    ReplayLog::run(&mut again, &log).unwrap();
    assert_eq!(again.state_hash(), w.state_hash());
}

// ---- コンソール ----

#[test]
fn console_parses_decide_choose_and_lists() {
    let mut w = world();
    let a = parse_console_line(&w, "decide AAA tax").unwrap();
    assert_eq!(
        a,
        ConsoleAction::Sim(SimCommand::ExecuteDecision {
            realm: AAA,
            decision: "tax".into()
        })
    );
    let a = parse_console_line(&w, "choose BBB 3 1").unwrap();
    assert_eq!(
        a,
        ConsoleAction::Sim(SimCommand::ChooseEventOption {
            realm: BBB,
            pending: 3,
            option: 1
        })
    );
    assert!(parse_console_line(&w, "choose BBB x 1").is_err());
    assert!(parse_console_line(&w, "decisions AAA").is_ok());
    steps(&mut w, DAY);
    let lines = w.scripted_lines(Some(AAA)).join("\n");
    assert!(
        lines.contains("決定 tax") && lines.contains("保留 0") && !lines.contains("hidden"),
        "{lines}"
    );
}
