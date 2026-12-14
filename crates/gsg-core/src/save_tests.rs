//! `save.rs` の単体テスト (`units_tests.rs` の帯状マップを使う)。
//!
//! ```text
//! P1 P2 P3 | P4 P5 P6 | P7 | P8   (AAA | BBB | CCC | DDD、横の辺コスト 1250)
//! ```

use serde_json::Value;

use super::*;
use crate::test_support::assert_save_load_trajectory_eq;
use crate::types::WorldEvent;
use crate::units::tests::{load, mv, p, set_parent, spawn, war, AAA, BBB, CCC, DDD};

/// 戦闘・移動途中・傀儡・複数の戦争がそろう準備 (tick 0 で行う)。
///
/// - CCC は BBB の傀儡。戦争は AAA–BBB と BBB–DDD の 2 つ。
/// - AAA のユニット 1 (P3) が P5 へ向かい、tick 3 に P4 の BBB ユニット 2 と戦闘になる。
/// - DDD のユニット 3 (P8) が CCC (BBB の傀儡) 領 P7・BBB 領 P6 を通って P5 へ向かう (占領しながら進む)。
/// - AAA のユニット 4 (P1) が自領 P2 へ向かう (戦闘と無関係な移動途中)。
fn setup(w: &mut World) {
    set_parent(w, CCC, Some(BBB));
    war(w, AAA, BBB);
    war(w, DDD, BBB);
    let a = spawn(w, AAA, 3);
    spawn(w, BBB, 4);
    mv(w, a, 5).unwrap();
    let d = spawn(w, DDD, 8);
    mv(w, d, 5).unwrap();
    let c = spawn(w, AAA, 1);
    mv(w, c, 2).unwrap();
}

fn base() -> World {
    load(None, None)
}

fn steps(w: &mut World, n: u64) {
    for _ in 0..n {
        w.step();
    }
}

/// 比較用の動的状態のスナップショット (`to_save` は動的状態をすべて含む) と dirty フラグ。
fn snapshot(w: &World) -> (WorldSave, bool) {
    (w.to_save(), w.lookup_dirty)
}

/// 戦闘中・移動途中で止めた World (tick 4) とそのセーブ。
fn mid_battle() -> (World, WorldSave) {
    let mut w = base();
    setup(&mut w);
    steps(&mut w, 4);
    let save = w.to_save();
    (w, save)
}

#[test]
fn roundtrip_mid_battle_moving_puppet_and_multiple_wars_restores_state_hash() {
    let (w, save) = mid_battle();
    // 前提: 戦闘中・戦闘と無関係な移動途中 (progress > 0)・傀儡あり・複数の戦争中。
    assert_eq!(w.battles().len(), 1);
    assert!(w
        .units()
        .iter()
        .any(|u| !w.in_battle(u.id) && u.movement.as_ref().is_some_and(|m| m.progress > Fixed::ZERO)));
    assert_eq!(w.realm(CCC).unwrap().parent, Some(BBB));
    assert_eq!(w.wars().len(), 2);

    let json = save.to_json_pretty();
    let parsed = WorldSave::from_json(&json).unwrap();
    assert_eq!(parsed, save);

    // 同じ内容のアセットを別ディレクトリから読んだ初期状態の World にロードする。
    let mut fresh = base();
    assert_ne!(fresh.state_hash(), w.state_hash());
    fresh.lookup_dirty = false;
    fresh.apply_save(&parsed).unwrap();
    assert_eq!(fresh.state_hash(), w.state_hash());
    assert_eq!(fresh.to_save(), save, "動的状態がすべて復元される");
    assert_eq!(fresh.units(), w.units());
    assert_eq!(fresh.battles(), w.battles());
    assert_eq!(fresh.clock().tick, 4);
    assert!(fresh.lookup_dirty);

    // 所有者が変わって `data_hash()` が変わった (プレイ中の) World にもロードできる。
    let mut playing = base();
    playing
        .apply_command(crate::command::SimCommand::SetOwner {
            state: StateId(3),
            realm: DDD,
        })
        .unwrap();
    assert_ne!(playing.data_hash(), save.data_hash);
    assert_eq!(playing.asset_data_hash(), save.data_hash);
    playing.apply_save(&parsed).unwrap();
    assert_eq!(playing.state_hash(), w.state_hash());
    assert_eq!(playing.state(StateId(3)).unwrap().owner, CCC);
}

#[test]
fn trajectory_after_load_matches_uninterrupted_run() {
    let world = base();
    // 戦闘開始前・開始の直前直後・戦闘中・日付の変わり目 (tick 24) の前後でセーブする。
    for t in [0, 1, 2, 3, 4, 5, 23, 24, 40] {
        let events = assert_save_load_trajectory_eq(&world, setup, t, 120);
        assert!(
            events.iter().any(|e| matches!(e, WorldEvent::BattleEnded { .. })),
            "t = {t}: 継続区間で戦闘が決着していない"
        );
        if t <= 5 {
            assert!(
                events.iter().any(|e| matches!(e, WorldEvent::ProvinceControllerChanged { .. })),
                "t = {t}: 継続区間で占領が起きていない"
            );
        }
    }
}

#[test]
fn save_without_units_or_wars_roundtrips() {
    let world = base();
    assert_save_load_trajectory_eq(&world, |_| {}, 3, 30);
}

#[test]
fn data_hash_mismatch_is_rejected_and_world_is_unchanged() {
    let (_, save) = mid_battle();
    // アセットを 1 か所 (rules.unit_speed) だけ変える。
    let mut other = load(Some(r#"{ "rules": { "unit_speed": 501 } }"#), None);
    steps(&mut other, 2);
    other.lookup_dirty = false;
    let before = snapshot(&other);
    let err = other.apply_save(&save).unwrap_err();
    assert_eq!(
        err,
        SaveError::DataHashMismatch {
            expected: save.data_hash,
            actual: other.data_hash(),
        }
    );
    assert_eq!(snapshot(&other), before);
}

/// JSON 改ざん関数。
type Tamper = fn(&mut Value);

/// JSON を改ざんして読み、`apply_save` の結果を返す。World が無変更であることも検査する。
fn apply_tampered(tamper: impl FnOnce(&mut Value)) -> Result<(), SaveError> {
    let (_, save) = mid_battle();
    let mut value: Value = serde_json::from_str(&save.to_json_pretty()).unwrap();
    tamper(&mut value);
    let tampered = WorldSave::from_json(&value.to_string()).expect("形式としては読める改ざん");
    let mut target = base();
    steps(&mut target, 1);
    target.lookup_dirty = false;
    let before = snapshot(&target);
    let result = target.apply_save(&tampered);
    assert!(result.is_err(), "改ざんしたセーブが受理された");
    assert_eq!(snapshot(&target), before, "失敗時に World が変わった");
    result
}

#[test]
fn tampered_values_are_rejected_by_state_hash_and_world_is_unchanged() {
    for tamper in [
        (|v: &mut Value| v["units"][0]["strength"] = "50".into()) as Tamper,
        |v| v["tick"] = 6.into(),
        |v| v["rng"][0] = "0x1".into(),
        |v| v["states"][1]["owner"] = 2.into(),
        |v| v["provinces"][1]["controller"] = 2.into(),
        |v| v["realms"][3]["parent"] = 1.into(),
        |v| v["next_unit_id"] = 99.into(),
        |v| v["battles"][0]["start_tick"] = 4.into(),
        |v| v["wars"].as_array_mut().unwrap().truncate(1),
    ] {
        let err = apply_tampered(tamper).unwrap_err();
        assert!(matches!(err, SaveError::StateHashMismatch { .. }), "{err}");
    }
}

#[test]
fn inconsistent_values_are_rejected_as_invalid_and_world_is_unchanged() {
    let cases: [(&str, Tamper); 16] = [
        ("unknown province", |v| v["units"][0]["location"] = 999.into()),
        ("sea location", |v| v["units"][0]["location"] = 9.into()),
        ("zero strength", |v| v["units"][0]["strength"] = "0".into()),
        ("over max strength", |v| v["units"][0]["strength"] = "100000".into()),
        ("unit id >= next", |v| v["next_unit_id"] = 2.into()),
        ("unsorted units", |v| v["units"].as_array_mut().unwrap().reverse()),
        ("empty path", |v| v["units"][0]["movement"]["path"] = serde_json::json!([])),
        ("missing battle unit", |v| v["battles"][0]["attackers"] = serde_json::json!([99])),
        ("defender elsewhere", |v| v["battles"][0]["defenders"] = serde_json::json!([4])),
        ("empty defenders", |v| v["battles"][0]["defenders"] = serde_json::json!([])),
        ("battle from the future", |v| v["battles"][0]["start_tick"] = 6.into()),
        ("reversed war pair", |v| v["wars"][0] = serde_json::json!([2, 1])),
        ("puppet at war", |v| v["wars"][0] = serde_json::json!([1, 3])),
        ("zero rng", |v| v["rng"] = serde_json::json!(["0x0", "0x0", "0x0", "0x0"])),
        ("missing province", |v| {
            v["provinces"].as_array_mut().unwrap().pop();
        }),
        ("parent cycle", |v| {
            v["realms"][1]["parent"] = 3.into();
            v["realms"][2]["parent"] = 1.into();
        }),
    ];
    for (name, tamper) in cases {
        let err = apply_tampered(tamper).unwrap_err();
        assert!(matches!(err, SaveError::Invalid { .. }), "{name}: {err}");
    }
    // 陸地以外の controller と海域ダミーステートの owner は変えられない。
    let err = apply_tampered(|v| v["provinces"][10]["controller"] = 1.into()).unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
    let err = apply_tampered(|v| v["states"][0]["owner"] = 1.into()).unwrap_err();
    assert!(matches!(err, SaveError::Invalid { .. }), "{err}");
}

#[test]
fn versions_are_checked_before_anything_else() {
    let err = apply_tampered(|v| v["save_format_version"] = (SAVE_FORMAT_VERSION + 1).into())
        .unwrap_err();
    assert_eq!(
        err,
        SaveError::UnsupportedVersion {
            found: SAVE_FORMAT_VERSION + 1,
            supported: SAVE_FORMAT_VERSION,
        }
    );
    let err = apply_tampered(|v| v["state_hash_version"] = (STATE_HASH_VERSION + 1).into())
        .unwrap_err();
    assert_eq!(
        err,
        SaveError::StateHashVersionMismatch {
            found: STATE_HASH_VERSION + 1,
            supported: STATE_HASH_VERSION,
        }
    );
}

#[test]
fn json_has_only_dynamic_fields_and_hex_hashes() {
    let (_, save) = mid_battle();
    let value: Value = serde_json::from_str(&save.to_json_pretty()).unwrap();
    let keys: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
    let mut expected = vec![
        "save_format_version",
        "state_hash_version",
        "data_hash",
        "expected_state_hash",
        "tick",
        "rng",
        "states",
        "provinces",
        "realms",
        "units",
        "next_unit_id",
        "wars",
        "battles",
        "next_battle_id",
        "match_outcome",
        "ai_realms",
        "ai_orders",
        "eliminated_realms",
        "variables",
    ];
    let mut keys_sorted = keys.clone();
    keys_sorted.sort_unstable();
    expected.sort_unstable();
    assert_eq!(keys_sorted, expected);

    assert_eq!(value["save_format_version"], SAVE_FORMAT_VERSION);
    assert_eq!(value["state_hash_version"], STATE_HASH_VERSION);
    let hex = |v: &Value| {
        let s = v.as_str().unwrap();
        assert!(s.starts_with("0x") && s.len() == 18, "{s}");
    };
    hex(&value["data_hash"]);
    hex(&value["expected_state_hash"]);
    let rng = value["rng"].as_array().unwrap();
    assert_eq!(rng.len(), 4);
    rng.iter().for_each(hex);
    assert_eq!(value["tick"], 4);
    assert_eq!(value["wars"], serde_json::json!([[1, 2], [2, 4]]));
    assert_eq!(value["provinces"][0], serde_json::json!({ "id": 0, "controller": null }));
    assert_eq!(value["units"][0]["movement"]["path"], serde_json::json!([4, 5]));
    assert_eq!(value["units"][0]["movement"]["progress"], "1250");
    assert_eq!(value["units"][1]["movement"], Value::Null);
    // 静的データ (名前・色など) は含まない。
    assert!(value["realms"][1].get("tag").is_none());
    assert!(value["provinces"][1].get("name").is_none());
}

#[test]
fn malformed_json_is_rejected_by_the_parser() {
    let (_, save) = mid_battle();
    let mut value: Value = serde_json::from_str(&save.to_json_pretty()).unwrap();
    value["extra"] = 1.into();
    assert!(WorldSave::from_json(&value.to_string()).is_err(), "未知のフィールド");

    let mut value: Value = serde_json::from_str(&save.to_json_pretty()).unwrap();
    value["units"][0]["color"] = 1.into();
    assert!(WorldSave::from_json(&value.to_string()).is_err(), "入れ子の未知のフィールド");

    let mut value: Value = serde_json::from_str(&save.to_json_pretty()).unwrap();
    value["data_hash"] = 12345.into();
    assert!(WorldSave::from_json(&value.to_string()).is_err(), "数値のハッシュ");

    let mut value: Value = serde_json::from_str(&save.to_json_pretty()).unwrap();
    value["rng"].as_array_mut().unwrap().pop();
    assert!(WorldSave::from_json(&value.to_string()).is_err(), "rng が 3 語");

    // BOM 付きでも読める。
    let with_bom = format!("\u{feff}{}", save.to_json_pretty());
    assert_eq!(WorldSave::from_json(&with_bom).unwrap(), save);
}

#[test]
fn peacetime_manual_occupation_can_be_saved_and_loaded() {
    // デバッグ用 SetController による平時の占領は M3c の仕様上ありうる状態なので、保存・復元できる。
    let world = base();
    assert_save_load_trajectory_eq(
        &world,
        |w| {
            w.apply_command(crate::command::SimCommand::SetController {
                province: p(3),
                realm: BBB,
            })
            .unwrap();
        },
        2,
        30,
    );
}
