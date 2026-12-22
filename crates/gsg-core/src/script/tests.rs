//! M4b-1: 変数スキーマと式のテスト。

use super::*;
use crate::command::SimCommand;
use crate::console_parser::{parse_console_line, ConsoleAction, Query};
use crate::loader::load_from_dir;
use crate::replay::{ReplayLog, ReplayRecorder};
use crate::test_support::{assert_save_load_trajectory_eq, sample_world, Fixture};
use crate::types::{LoadError, ProvinceId, RealmId};

const AAA: RealmId = RealmId(1);
const BBB: RealmId = RealmId(2);

const VARS: &str = r#"{
  "tokens": ["war", "peace", "ceasefire"],
  "variables": [
    { "name": "realm.morale", "type": "fixed", "default": 1, "min": 0, "max": 2 },
    { "name": "realm.stance", "type": "token", "default": "peace" },
    { "name": "realm.rival", "type": "realm" },
    { "name": "realm.founded", "type": "fixed", "access": "readonly" },
    { "name": "realm.secret", "type": "fixed", "access": "internal" },
    { "name": "global.tension", "type": "fixed" },
    { "name": "province.fort", "type": "bool" }
  ],
  "formulas": [
    { "name": "realm.power", "type": "fixed", "expr": "realm.strength * realm.morale + this.land_count" },
    { "name": "realm.double_power", "type": "fixed", "expr": "realm.power * 2" },
    { "name": "global.total_land", "type": "fixed", "expr": "sum(realms, realm.land_count)" }
  ],
  "initial": [
    { "variable": "realm.stance", "target": "BBB", "value": "'war'" },
    { "variable": "realm.rival", "target": "AAA", "value": "@BBB" },
    { "variable": "realm.founded", "target": "AAA", "value": "1200 + global.land_count" },
    { "variable": "province.fort", "target": 3, "value": "true" }
  ]
}"#;

fn write_with_vars(json: &str) -> crate::test_support::TempDir {
    let dir = Fixture::default().write();
    std::fs::write(dir.join(VARIABLES_FILE), json).unwrap();
    dir
}

fn world_with_vars(json: &str) -> World {
    load_from_dir(write_with_vars(json)).unwrap_or_else(|e| panic!("{e}"))
}

fn load_errors(json: &str) -> Vec<String> {
    match load_from_dir(write_with_vars(json)) {
        Err(LoadError::Script { errors, .. }) => errors,
        Err(e) => panic!("想定外のエラー: {e}"),
        Ok(_) => panic!("ロードに成功してしまった"),
    }
}

fn eval(w: &World, src: &str) -> Result<Value, ScriptError> {
    w.eval_expr(src, Bindings::default())
}

fn eval_in(w: &World, realm: RealmId, src: &str) -> Result<Value, ScriptError> {
    w.eval_expr(src, Bindings::realm(realm))
}

fn fx(s: &str) -> Value {
    Value::Fixed(s.parse().unwrap())
}

fn spawn(w: &mut World, owner: RealmId, p: u16) {
    w.apply_command(SimCommand::SpawnUnit {
        owner,
        province: ProvinceId(p),
        unit_type: None,
    })
    .unwrap();
}

// ---- 組み込みの状態と演算 ----

#[test]
fn builtins_read_world_state_without_a_variables_file() {
    let mut w = sample_world();
    assert!(!w.script().present);
    spawn(&mut w, AAA, 1);
    spawn(&mut w, AAA, 2);
    assert_eq!(eval(&w, "global.land_count").unwrap(), fx("3"));
    assert_eq!(eval_in(&w, AAA, "realm.land_count").unwrap(), fx("2"));
    assert_eq!(eval(&w, "@BBB.land_count").unwrap(), fx("1"));
    assert_eq!(eval(&w, "@aaa.unit_count").unwrap(), fx("2"));
    assert_eq!(eval_in(&w, AAA, "realm.strength").unwrap(), fx("200"));
    assert_eq!(eval_in(&w, AAA, "realm.resource.main").unwrap(), Value::Fixed(w.stockpile(AAA)));
    assert_eq!(eval_in(&w, AAA, "realm.parent == none").unwrap(), Value::Bool(true));
    assert_eq!(eval(&w, "@CCC.eliminated").unwrap(), Value::Bool(true));
    assert_eq!(
        eval(&w, "count(provinces, province.controller == @AAA)").unwrap(),
        fx("2")
    );
    assert_eq!(eval(&w, "sum(units, unit.strength) / 4").unwrap(), fx("50"));
    assert_eq!(eval(&w, "any(units, unit.location == unit.location and unit.owner == @BBB)").unwrap(), Value::Bool(false));
    assert_eq!(eval(&w, "all(realms, realm.is_top)").unwrap(), Value::Bool(true));
    // 最も陸地の多い陣営 (reduce と acc)。
    assert_eq!(
        eval(
            &w,
            "reduce(realms, none, if(acc == none, realm, if(realm.land_count > acc.land_count, realm, acc)))"
        )
        .unwrap(),
        Value::Realm(AAA)
    );
    assert_eq!(eval(&w, "min(3, 1.5, 2) + max(-1, -2) + abs(-0.25)").unwrap(), fx("0.75"));
    assert_eq!(eval(&w, "sqrt(2)").unwrap(), fx("1.414"));
    assert_eq!(eval(&w, "floor(1.9) + ceil(1.1) + clamp(5, 0, 3)").unwrap(), fx("6"));
    assert_eq!(eval(&w, "not (1 < 2) or 2 >= 2 && true != false").unwrap(), Value::Bool(true));
    assert_eq!(eval(&w, "at_war(@AAA, @BBB)").unwrap(), Value::Bool(false));
    w.apply_command(SimCommand::DeclareWar { a: AAA, b: BBB }).unwrap();
    assert_eq!(eval(&w, "at_war(@AAA, @BBB) and @AAA.war_count == 1").unwrap(), Value::Bool(true));
}

#[test]
fn division_by_zero_overflow_and_step_limit_are_errors_not_silent_values() {
    let w = sample_world();
    assert_eq!(
        eval(&w, "1 / (2 - 2)"),
        Err(ScriptError::Eval(EvalError::DivisionByZero))
    );
    assert_eq!(
        eval(&w, "9223372036854775 * 10"),
        Err(ScriptError::Eval(EvalError::Overflow))
    );
    assert_eq!(eval(&w, "sqrt(-1)"), Err(ScriptError::Eval(EvalError::NegativeSqrt)));
    // 0 除算は集計の途中でも止まる。
    assert_eq!(
        eval(&w, "sum(provinces, 1 / (province.unit_count))"),
        Err(ScriptError::Eval(EvalError::DivisionByZero))
    );
    // 入れ子の集計 (3^12 回) は上限で止まる。
    let mut deep = "1".to_string();
    for _ in 0..12 {
        deep = format!("sum(provinces, {deep})");
    }
    assert_eq!(
        eval(&w, &deep),
        Err(ScriptError::Eval(EvalError::StepLimit(DEFAULT_MAX_STEPS)))
    );
    // 上限は variables.json で変えられる。
    let small = world_with_vars(r#"{ "max_steps": 10 }"#);
    assert!(eval(&small, "1 + 2").is_ok());
    assert_eq!(
        eval(&small, "sum(provinces, 1) + sum(provinces, 1) + sum(provinces, 1)"),
        Err(ScriptError::Eval(EvalError::StepLimit(10)))
    );
    // 短絡評価: 右側の 0 除算は評価しない。
    assert_eq!(eval(&w, "false and 1 / 0 > 0").unwrap(), Value::Bool(false));
    assert_eq!(eval(&w, "if(true, 1, 1 / 0)").unwrap(), fx("1"));
}

#[test]
fn type_and_name_errors_are_reported_at_compile_time() {
    let w = world_with_vars(VARS);
    let compile_err = |src: &str| match eval(&w, src) {
        Err(ScriptError::Compile(m)) => m,
        other => panic!("`{src}` がコンパイルエラーにならない: {other:?}"),
    };
    assert!(compile_err("1 + true").contains("fixed 型と bool 型"));
    assert!(compile_err("'nope' == 'war'").contains("tokens で宣言されていません"));
    assert!(compile_err("realm.strength").contains("束縛されていません"));
    assert!(compile_err("@AAA.resource.gold").contains("予約済み"));
    assert!(compile_err("@AAA.secret").contains("internal"));
    assert!(compile_err("@AAA.nothing").contains("フィールド `nothing`"));
    assert!(compile_err("@ZZZ").contains("@ZZZ"));
    assert!(compile_err("sum(realms, true)").contains("fixed 型が要ります"));
    assert!(compile_err("if(true, 1, @AAA)").contains("型が違います"));
    assert!(compile_err("acc").contains("reduce"));
    assert!(compile_err("1 < 2 < 3").contains("連鎖"));
    assert!(compile_err("realms").contains("第 1 引数"));
    assert!(compile_err("@AAA.morale.x").contains("持ちません"));
    assert!(compile_err("frobnicate(1)").contains("関数"));
}

// ---- variables.json ----

#[test]
fn custom_variables_formulas_and_initial_values_are_loaded() {
    let mut w = world_with_vars(VARS);
    assert!(w.script().present);
    assert_eq!(w.script().tokens(), ["ceasefire", "peace", "war"], "UTF-8 バイト順");
    assert_eq!(eval(&w, "@AAA.morale").unwrap(), fx("1"));
    assert_eq!(eval(&w, "@AAA.stance == 'peace' and @BBB.stance == 'war'").unwrap(), Value::Bool(true));
    assert_eq!(eval(&w, "@AAA.rival").unwrap(), Value::Realm(BBB));
    assert_eq!(eval(&w, "@BBB.rival").unwrap(), Value::Realm(RealmId(0)));
    assert_eq!(eval(&w, "@AAA.founded").unwrap(), fx("1203"));
    assert_eq!(eval(&w, "count(provinces, province.fort)").unwrap(), fx("1"));
    spawn(&mut w, AAA, 1);
    assert_eq!(eval(&w, "@AAA.power").unwrap(), fx("102"));
    assert_eq!(eval(&w, "@AAA.double_power").unwrap(), fx("204"));
    assert_eq!(eval(&w, "global.total_land").unwrap(), fx("3"));
    assert_eq!(w.formula_value("realm.power", Some(Value::Realm(AAA))).unwrap(), fx("102"));
    // 初期値と既定値だけで、既定値と同じ値は持たない。
    assert_eq!(w.variables().len(), 4);
}

#[test]
fn set_variable_checks_access_type_range_and_target() {
    let mut w = world_with_vars(VARS);
    let set = |w: &mut World, var: &str, target: Option<u32>, value: &str| {
        w.apply_command(SimCommand::SetVariable {
            variable: var.into(),
            target,
            value: value.into(),
        })
    };
    let before = w.state_hash();
    let r = set(&mut w, "realm.morale", Some(1), "realm.morale + 0.5").unwrap();
    assert_eq!(r.message, "realm.morale = 1.5");
    assert_ne!(w.state_hash(), before);
    assert_eq!(eval(&w, "@AAA.morale").unwrap(), fx("1.5"));

    let err = |r: Result<crate::command::CommandResult, crate::types::CommandError>| r.unwrap_err().to_string();
    assert!(err(set(&mut w, "realm.morale", Some(1), "3")).contains("範囲"));
    assert!(err(set(&mut w, "realm.morale", Some(1), "true")).contains("fixed 型"));
    assert!(err(set(&mut w, "realm.founded", Some(1), "1")).contains("readonly"));
    assert!(err(set(&mut w, "realm.power", Some(1), "1")).contains("readonly"));
    assert!(err(set(&mut w, "realm.strength", Some(1), "1")).contains("readonly"));
    assert!(err(set(&mut w, "realm.nothing", Some(1), "1")).contains("宣言されていません"));
    assert!(err(set(&mut w, "realm.morale", None, "1")).contains("ID が要ります"));
    assert!(err(set(&mut w, "realm.morale", Some(0), "1")).contains("ありません"));
    assert!(err(set(&mut w, "global.tension", Some(1), "1")).contains("要りません"));
    assert!(err(set(&mut w, "realm.stance", Some(1), "'truce'")).contains("宣言されていません"));
    assert_eq!(eval(&w, "@AAA.morale").unwrap(), fx("1.5"), "失敗したコマンドは何も変えない");

    // internal は式から読めないが、コマンドでは書ける。
    set(&mut w, "realm.secret", Some(1), "7").unwrap();
    assert_eq!(w.variable_value(w.script().variable_index("realm.secret").unwrap(), ScopeKey::Realm(AAA)), Some(fx("7")));
    // 既定値に戻すと値を持たなくなる (state_hash も初期と同じ)。
    set(&mut w, "realm.secret", Some(1), "0").unwrap();
    set(&mut w, "realm.morale", Some(1), "1").unwrap();
    assert_eq!(w.state_hash(), before);
    set(&mut w, "global.tension", None, "global.land_count * 2").unwrap();
    set(&mut w, "province.fort", Some(3), "false").unwrap();
    assert_eq!(eval(&w, "global.tension").unwrap(), fx("6"));
    assert_eq!(eval(&w, "any(provinces, province.fort)").unwrap(), Value::Bool(false));
}

#[test]
fn static_validation_reports_all_errors_in_variables_json() {
    let errors = load_errors(
        r#"{
          "tokens": ["a", "a", "it's"],
          "variables": [
            { "name": "realm.resource.gold", "type": "fixed" },
            { "name": "realm.strength", "type": "fixed" },
            { "name": "unit.morale", "type": "fixed" },
            { "name": "realm.x", "type": "fixed", "default": true },
            { "name": "realm.y", "type": "fixed", "default": 5, "max": 3 },
            { "name": "realm.t", "type": "token", "default": "zzz" },
            { "name": "realm.dup", "type": "bool" },
            { "name": "realm.dup", "type": "bool" },
            { "name": "Realm.Bad", "type": "bool" }
          ],
          "formulas": [
            { "name": "realm.f", "type": "bool", "expr": "realm.strength + 1" },
            { "name": "realm.g", "type": "fixed", "expr": "realm.h" },
            { "name": "realm.h", "type": "fixed", "expr": "realm.g" },
            { "name": "realm.u", "type": "fixed", "expr": "'nope' == 'a'" }
          ]
        }"#,
    );
    let all = errors.join("\n");
    for needle in [
        "Token `a` が重複",
        "`it's` は使えません",
        "予約されています",
        "組み込みの状態 `realm.strength`",
        "unit スコープ",
        "default に 真偽値 は使えません",
        "範囲",
        "default の Token `zzz`",
        "`realm.dup` が重複",
        "スコープ `Realm`",
        "宣言は bool 型ですが、式は fixed 型",
        "循環",
        "tokens で宣言されていません",
    ] {
        assert!(all.contains(needle), "`{needle}` が報告されていない:\n{all}");
    }

    let errors = load_errors(
        r#"{
          "tokens": ["a"],
          "variables": [
            { "name": "realm.k", "type": "token" },
            { "name": "realm.n", "type": "fixed", "max": 10 }
          ],
          "formulas": [{ "name": "realm.f", "type": "fixed", "expr": "1" }],
          "initial": [
            { "variable": "realm.f", "target": "AAA", "value": "1" },
            { "variable": "realm.strength", "target": "AAA", "value": "1" },
            { "variable": "realm.k", "target": "AAA", "value": "'b'" },
            { "variable": "realm.k", "target": "ZZZ", "value": "'a'" },
            { "variable": "realm.n", "target": "AAA", "value": "true" },
            { "variable": "realm.n", "target": "BBB", "value": "20" },
            { "variable": "realm.n", "target": "CCC", "value": "1 / 0" },
            { "variable": "realm.missing", "target": "AAA", "value": "1" }
          ]
        }"#,
    );
    let all = errors.join("\n");
    for needle in [
        "`realm.f` は組み込みの状態か式で定義する値 (readonly)",
        "`realm.strength` は組み込みの状態か式で定義する値 (readonly)",
        "Token `'b'`",
        "陣営 `ZZZ`",
        "変数は fixed 型ですが、値は bool 型",
        "範囲",
        "0 で割りました",
        "`realm.missing` は宣言されていません",
    ] {
        assert!(all.contains(needle), "`{needle}` が報告されていない:\n{all}");
    }
}

#[test]
fn token_numbering_does_not_depend_on_declaration_order() {
    let a = world_with_vars(VARS);
    let b = world_with_vars(&VARS.replace(
        r#""tokens": ["war", "peace", "ceasefire"]"#,
        r#""tokens": ["ceasefire", "war", "peace"]"#,
    ));
    assert_eq!(a.script().tokens(), b.script().tokens());
    assert_eq!(a.data_hash(), b.data_hash());
    assert_eq!(a.state_hash(), b.state_hash());
    // 日本語の Token も UTF-8 バイト順。
    let w = world_with_vars(r#"{ "tokens": ["和平", "war", "戦争", "Peace"] }"#);
    assert_eq!(w.script().tokens(), ["Peace", "war", "和平", "戦争"]);
    assert_eq!(eval(&w, "'戦争' != '和平'").unwrap(), Value::Bool(true));
}

#[test]
fn data_hash_covers_variables_json_only_when_present() {
    let plain = sample_world();
    let empty = world_with_vars("{}");
    let with = world_with_vars(VARS);
    assert_ne!(plain.data_hash(), empty.data_hash());
    assert_ne!(empty.data_hash(), with.data_hash());
    let changed = world_with_vars(&VARS.replace(r#""max": 2"#, r#""max": 3"#));
    assert_ne!(with.data_hash(), changed.data_hash());
    // 書式 (空白・キー順) だけの違いでは変わらない。
    let reformatted = world_with_vars(&VARS.replace("\n", " ").replace("  ", " "));
    assert_eq!(with.data_hash(), reformatted.data_hash());
}

#[test]
fn variables_are_saved_loaded_and_continue_identically() {
    let world = world_with_vars(VARS);
    let setup = |w: &mut World| {
        for (var, target, value) in [
            ("realm.morale", Some(2), "1.75"),
            ("realm.stance", Some(1), "'ceasefire'"),
            ("realm.rival", Some(2), "@AAA"),
            ("global.tension", None, "3"),
            ("province.fort", Some(1), "true"),
        ] {
            w.apply_command(SimCommand::SetVariable {
                variable: var.into(),
                target,
                value: value.into(),
            })
            .unwrap();
        }
    };
    assert_save_load_trajectory_eq(&world, setup, 5, 30);

    let mut w = world.clone();
    setup(&mut w);
    let save = w.to_save();
    let json = save.to_json_pretty();
    assert!(json.contains(r#""token": "ceasefire""#), "Token は名前で保存する:\n{json}");
    // 宣言されていない Token・範囲外の値は読み込めない。
    let mut bad = save.clone();
    bad.variables[0].value = crate::save::SavedValue::Fixed("5".parse().unwrap());
    let mut target = world.clone();
    assert!(target.apply_save(&bad).is_err());
    let mut bad = save.clone();
    for v in &mut bad.variables {
        if let crate::save::SavedValue::Token(t) = &mut v.value {
            *t = "truce".into();
        }
    }
    assert!(target.apply_save(&bad).unwrap_err().to_string().contains("truce"));
    assert_eq!(target.state_hash(), world.state_hash(), "失敗したロードは何も変えない");
}

#[test]
fn set_variable_is_recorded_in_replays_and_reproduces_the_hash() {
    let mut w = world_with_vars(VARS);
    let mut rec = ReplayRecorder::start(&mut w, 5);
    for _ in 0..30 {
        w.step();
    }
    rec.apply(
        &mut w,
        SimCommand::SetVariable {
            variable: "realm.morale".into(),
            target: Some(1),
            value: "realm.morale * 1.5".into(),
        },
    )
    .unwrap();
    for _ in 0..30 {
        w.step();
    }
    let log = rec.finish(&w);
    let json = log.to_json_pretty();
    assert!(json.contains(r#""kind": "set_variable""#), "{json}");
    let mut fresh = world_with_vars(VARS);
    let outcome = ReplayLog::run(&mut fresh, &ReplayLog::from_json(&json).unwrap()).unwrap();
    assert_eq!(outcome.end_state_hash, w.state_hash());
}

#[test]
fn console_parses_eval_and_setvar() {
    let w = world_with_vars(VARS);
    assert_eq!(
        parse_console_line(&w, "eval @AAA: realm.morale  +  1").unwrap(),
        ConsoleAction::Query(Query::Eval {
            realm: Some(AAA),
            expr: "realm.morale  +  1".into()
        })
    );
    assert_eq!(
        parse_console_line(&w, "eval @AAA.morale == 1").unwrap(),
        ConsoleAction::Query(Query::Eval {
            realm: None,
            expr: "@AAA.morale == 1".into()
        })
    );
    assert_eq!(
        parse_console_line(&w, "setvar realm.stance bbb 'peace'").unwrap(),
        ConsoleAction::Sim(SimCommand::SetVariable {
            variable: "realm.stance".into(),
            target: Some(2),
            value: "'peace'".into()
        })
    );
    assert_eq!(
        parse_console_line(&w, "set_var global.tension - 2 * 3").unwrap(),
        ConsoleAction::Sim(SimCommand::SetVariable {
            variable: "global.tension".into(),
            target: None,
            value: "2 * 3".into()
        })
    );
    assert!(parse_console_line(&w, "eval").is_err());
    assert!(parse_console_line(&w, "setvar realm.morale AAA").is_err());
}

// ---- M7a: Realm ごとの集計 ----

const COUNT_VARS: &str = r#"{ "formulas": [
    { "name": "realm.f_land", "type": "fixed", "expr": "realm.land_count" },
    { "name": "realm.f_units", "type": "fixed", "expr": "realm.unit_count" },
    { "name": "realm.f_strength", "type": "fixed", "expr": "realm.strength" },
    { "name": "global.f_total", "type": "fixed",
      "expr": "sum(realms, realm.f_land * 100 + realm.f_units * 10 + realm.f_strength)" }
] }"#;

/// AAA (陸 2・部隊 2) ← BBB (属国、陸 1・部隊 1) ← CCC (属国、陸も部隊もなし)、DDD (陸なし・部隊 1)。
fn count_world() -> World {
    let dir = crate::test_support::realm_tree_fixture().write();
    std::fs::write(dir.join(VARIABLES_FILE), COUNT_VARS).unwrap();
    std::fs::write(
        dir.join("data/units.json"),
        r#"[{"owner":"AAA","province":1,"strength":"33.333"},
            {"owner":"BBB","province":3,"strength":"0.001"},
            {"owner":"DDD","province":2},
            {"owner":"AAA","province":2,"strength":"66.668"}]"#,
    )
    .unwrap();
    load_from_dir(dir).unwrap_or_else(|e| panic!("{e}"))
}

fn eval_counted(w: &World, r: RealmId, src: &str, counts: &std::cell::OnceCell<RealmCounts>) -> Value {
    let scope = Bindings::realm(r);
    let expr = compile::compile_standalone(w.script(), w, src, scope).unwrap();
    evaluate_with_counts(w, &expr, scope, counts).unwrap()
}

#[test]
fn realm_counts_give_the_same_values_as_scanning() {
    let mut w = count_world();
    // ステートの所有者と違う国が支配する県も、直接の支配で数える。
    w.apply_command(SimCommand::SetController {
        province: ProvinceId(2),
        realm: BBB,
    })
    .unwrap();
    let counts = std::cell::OnceCell::new();
    for id in 0..w.realms.len() as u16 {
        for src in [
            "realm.land_count",
            "realm.unit_count",
            "realm.strength",
            "realm.f_land",
            "realm.f_units",
            "realm.f_strength",
            "global.f_total",
            "sum(realms, realm.land_count + realm.unit_count + realm.strength)",
        ] {
            assert_eq!(
                eval_counted(&w, RealmId(id), src, &counts),
                eval_in(&w, RealmId(id), src).unwrap(),
                "realm {id}: {src}"
            );
        }
    }
    let row = |r: u16| {
        ["realm.land_count", "realm.unit_count", "realm.strength"]
            .map(|s| eval_counted(&w, RealmId(r), s, &counts))
    };
    assert_eq!(row(1), [fx("1"), fx("2"), fx("100.001")], "AAA: 属国の分を含めない");
    assert_eq!(row(2), [fx("2"), fx("1"), fx("0.001")], "BBB: 属国でも自分の分を数える");
    assert_eq!(row(3), [fx("0"), fx("0"), fx("0")], "CCC: 陸地も部隊もない");
    assert_eq!(row(4), [fx("0"), fx("1"), fx("100")], "DDD: 部隊だけ");
}

#[test]
fn realm_counts_are_computed_only_when_referenced() {
    let w = count_world();
    let counts = std::cell::OnceCell::new();
    for src in [
        "global.day >= 0 and realm.war_count == 0",
        "realm.side_land_count + realm.free_land_count",
        "count(units, unit.owner == realm)",
        // 短絡で評価されない側にあるだけなら集計しない。
        "false and realm.land_count > 0",
    ] {
        eval_counted(&w, AAA, src, &counts);
        assert!(counts.get().is_none(), "{src}");
    }
    eval_counted(&w, AAA, "realm.unit_count", &counts);
    assert!(counts.get().is_some());
}
