//! `gsg-cli validate` の結合テスト。
//!
//! 合成フィクスチャでは gsg-cli の依存を増やさないよう、PNG を標準ライブラリだけで書き出す
//! (8bit RGB・無圧縮の zlib stored ブロック)。`assets/` (日本地図) の結果は固定値で検査する。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_gsg-cli")
}

fn assets_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(cli_bin())
        .args(args)
        .output()
        .expect("gsg-cli バイナリの起動に失敗")
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), n));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

// ---- 最小 PNG エンコーダ (テスト専用) ----

fn crc32(bytes: &[u8]) -> u32 {
    // IEEE 802.3 (PNG 仕様) の CRC-32。
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn write_png(path: &Path, width: u32, height: u32, pixels: &[[u8; 3]]) {
    assert_eq!(pixels.len(), (width * height) as usize);
    let mut raw = Vec::with_capacity((width * height * 3 + height) as usize);
    for y in 0..height as usize {
        raw.push(0); // filter: None
        for x in 0..width as usize {
            raw.extend_from_slice(&pixels[y * width as usize + x]);
        }
    }
    // zlib ストリーム: ヘッダ + 最終 stored ブロック 1 個 + Adler-32。
    assert!(raw.len() <= 0xFFFF, "テスト用 PNG は 64 KiB 以下に収める");
    let mut zlib = vec![0x78, 0x01, 0x01];
    let len = raw.len() as u16;
    zlib.extend_from_slice(&len.to_le_bytes());
    zlib.extend_from_slice(&(!len).to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8bit RGB / deflate / filter 0 / no interlace
    push_chunk(&mut out, b"IHDR", &ihdr);
    push_chunk(&mut out, b"IDAT", &zlib);
    push_chunk(&mut out, b"IEND", &[]);
    fs::write(path, out).unwrap();
}

// ---- 合成フィクスチャ ----

/// 6x2 マップ:
/// 行0 = [海, P1, P4(sea), P2, P2, P5(impassable)]
/// 行1 = [海, 海, 海, P3, P3, 海]
///
/// - P1: 陸地の隣接なし (孤立)
/// - P2-P3: 画像上で隣接、P2-P6 は adjacencies.json の海峡で接続
/// - P6: 定義はあるが画像に出現しない
/// - BBB: 所有ステートなし
///   => isolated_land / land_components / realm_without_states / province_not_in_map が各 1 件。
struct Fixture {
    realms: &'static str,
    states: &'static str,
    provinces: &'static str,
    adjacencies: &'static str,
    pixels: Vec<[u8; 3]>,
}

impl Fixture {
    fn one_of_each_warning() -> Self {
        let sea = [0, 0, 255];
        Self {
            realms: r#"[
                {"tag":"AAA","name":"Alpha","color":[200,0,0]},
                {"tag":"BBB","name":"Beta","color":[0,200,0]}]"#,
            states: r#"[
                {"id":1,"name":"S1","owner":"AAA","color":[10,10,10]},
                {"id":2,"name":"S2","owner":"AAA","color":[20,20,20]}]"#,
            provinces: r#"{"sea_rgb":[0,0,255],"provinces":[
                {"id":1,"name":"Isolated","rgb":[1,1,1],"state_id":1},
                {"id":2,"name":"Mainland","rgb":[2,2,2],"state_id":2},
                {"id":3,"name":"Mainland2","rgb":[3,3,3],"state_id":2},
                {"id":4,"name":"SeaTile","rgb":[4,4,4],"kind":"sea"},
                {"id":5,"name":"Alps","rgb":[5,5,5],"kind":"impassable"},
                {"id":6,"name":"OffMap","rgb":[6,6,6],"state_id":1}]}"#,
            adjacencies: r#"[{"from":2,"to":6,"kind":"strait","cost_multiplier":1.5}]"#,
            pixels: vec![
                sea,
                [1, 1, 1],
                [4, 4, 4],
                [2, 2, 2],
                [2, 2, 2],
                [5, 5, 5], //
                sea,
                sea,
                sea,
                [3, 3, 3],
                [3, 3, 3],
                sea,
            ],
        }
    }

    fn write(&self) -> TempDir {
        let dir = TempDir::new("gsg_cli_validate_fixture");
        fs::create_dir_all(dir.path.join("data")).unwrap();
        fs::create_dir_all(dir.path.join("map")).unwrap();
        fs::write(dir.path.join("data/realms.json"), self.realms).unwrap();
        fs::write(dir.path.join("data/states.json"), self.states).unwrap();
        fs::write(dir.path.join("data/provinces.json"), self.provinces).unwrap();
        fs::write(dir.path.join("data/adjacencies.json"), self.adjacencies).unwrap();
        write_png(
            &dir.path.join("map/japan_provinces.png"),
            6,
            2,
            &self.pixels,
        );
        dir
    }
}

fn validate_json(assets: &Path) -> (Option<i32>, Value) {
    let out = run_cli(&["validate", "--assets", assets.to_str().unwrap(), "--json"]);
    let json: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "JSON 出力を解析できない: {e}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (out.status.code(), json)
}

fn kinds(json: &Value) -> Vec<String> {
    json["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["kind"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn japan_assets_validate_with_pinned_stats_and_no_warnings() {
    let (code, json) = validate_json(&assets_dir());
    assert_eq!(code, Some(0), "{json}");
    assert_eq!(json["ok"], true);
    assert_eq!(json["errors"].as_array().unwrap().len(), 0);
    assert_eq!(json["warnings"].as_array().unwrap().len(), 0, "{json}");

    assert_eq!(json["stats"]["provinces"], 47);
    assert_eq!(json["stats"]["land"], 47);
    assert_eq!(json["stats"]["sea"], 0);
    assert_eq!(json["stats"]["lake"], 0);
    assert_eq!(json["stats"]["impassable"], 0);
    assert_eq!(json["stats"]["states"], 8);
    assert_eq!(json["stats"]["realms"], 3);
    assert_eq!(json["stats"]["land_components"], 1);
}

#[test]
fn synthetic_fixture_reports_each_warning_kind_once() {
    let fixture = Fixture::one_of_each_warning().write();
    let (code, json) = validate_json(&fixture.path);
    assert_eq!(code, Some(0), "{json}");
    assert_eq!(json["ok"], true);

    assert_eq!(
        kinds(&json),
        vec![
            "isolated_land",
            "land_components",
            "realm_without_states",
            "province_not_in_map"
        ],
        "{json}"
    );

    let warnings = json["warnings"].as_array().unwrap();
    assert_eq!(warnings[0]["province"], 1, "孤立した陸プロヴィンス");
    assert!(warnings[0]["message"]
        .as_str()
        .unwrap()
        .contains("Isolated"));
    assert!(
        warnings[1].get("province").is_none(),
        "成分警告はプロヴィンス単位ではない"
    );
    // 代表は各成分の最小 ID を ID 昇順で並べたもの (決定論的)。
    assert!(
        warnings[1]["message"]
            .as_str()
            .unwrap()
            .contains("代表プロヴィンス (各成分の最小 ID): 1, 2"),
        "{json}"
    );
    assert!(warnings[2]["message"].as_str().unwrap().contains("BBB"));
    assert_eq!(warnings[3]["province"], 6, "画像に無いプロヴィンス");

    assert_eq!(json["stats"]["provinces"], 6);
    assert_eq!(json["stats"]["land"], 4);
    assert_eq!(json["stats"]["sea"], 1);
    assert_eq!(json["stats"]["lake"], 0);
    assert_eq!(json["stats"]["impassable"], 1);
    assert_eq!(json["stats"]["states"], 2);
    assert_eq!(json["stats"]["realms"], 2);
    assert_eq!(json["stats"]["land_components"], 2);
}

#[test]
fn load_error_exits_1_and_is_reported() {
    let fixture = Fixture::one_of_each_warning().write();
    fs::write(fixture.path.join("data/states.json"), "[oops").unwrap();
    let assets = fixture.path.to_str().unwrap();

    let out = run_cli(&["validate", "--assets", assets, "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["ok"], false);
    assert_eq!(json["errors"].as_array().unwrap().len(), 1);
    assert!(json["errors"][0].as_str().unwrap().contains("states.json"));
    assert_eq!(json["warnings"].as_array().unwrap().len(), 0);
    assert_eq!(json["stats"]["provinces"], 0);

    // 人間向け出力では stderr にエラーを出し、stdout は空。
    let human = run_cli(&["validate", "--assets", assets]);
    assert_eq!(human.status.code(), Some(1));
    assert!(human.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&human.stderr).contains("states.json"),
        "stderr: {}",
        String::from_utf8_lossy(&human.stderr)
    );
}

/// M7a: 任意項目の綴り間違いを、警告 0 件の成功で済ませない。
#[test]
fn misspelled_optional_key_exits_1_and_names_the_key() {
    let mut fixture = Fixture::one_of_each_warning();
    fixture.realms = r#"[
        {"tag":"AAA","name":"Alpha","color":[200,0,0],"stokpile":10},
        {"tag":"BBB","name":"Beta","color":[0,200,0]}]"#;
    let e = validate_errors(&fixture.write().path);
    assert!(e.contains("realms.json") && e.contains("`stokpile`"), "{e}");
}

// ---- M5a: 修正値・州タグ・on_actions の検証 ----

/// 合成フィクスチャの Mainland (P2) に州タグ `capital` を付け、`data/modifiers.json` と
/// `data/events.json` を足したもの。
fn modifier_fixture(modifiers: &str, events: Option<&str>) -> TempDir {
    let mut fixture = Fixture::one_of_each_warning();
    fixture.provinces = r#"{"sea_rgb":[0,0,255],"provinces":[
        {"id":1,"name":"Isolated","rgb":[1,1,1],"state_id":1},
        {"id":2,"name":"Mainland","rgb":[2,2,2],"state_id":2,"tags":["capital"]},
        {"id":3,"name":"Mainland2","rgb":[3,3,3],"state_id":2},
        {"id":4,"name":"SeaTile","rgb":[4,4,4],"kind":"sea"},
        {"id":5,"name":"Alps","rgb":[5,5,5],"kind":"impassable"},
        {"id":6,"name":"OffMap","rgb":[6,6,6],"state_id":1}]}"#;
    let dir = fixture.write();
    fs::write(dir.path.join("data/modifiers.json"), modifiers).unwrap();
    if let Some(e) = events {
        fs::write(dir.path.join("data/events.json"), e).unwrap();
    }
    dir
}

const GOOD_MODIFIERS: &str = r#"{
  "modifiers": [ { "id": "capital", "effects": [ { "target": "resource_income", "add": 3 } ] },
                 { "id": "rally", "effects": [ { "target": "unit_attack", "mult": 0.1 } ] } ],
  "province_tags": { "capital": ["capital"] } }"#;

fn validate_errors(assets: &Path) -> String {
    let (code, json) = validate_json(assets);
    assert_eq!(code, Some(1), "{json}");
    assert_eq!(json["ok"], false);
    json["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.as_str().unwrap().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn validate_accepts_modifiers_tags_and_on_actions() {
    let ev = r#"{ "on_actions": { "on_startup": [ { "effect": "add_modifier", "id": "rally", "days": 30 } ] } }"#;
    let dir = modifier_fixture(GOOD_MODIFIERS, Some(ev));
    let (code, json) = validate_json(&dir.path);
    assert_eq!(code, Some(0), "{json}");
    assert_eq!(json["ok"], true);
}

#[test]
fn validate_reports_unknown_modifier_target() {
    let bad = r#"{ "modifiers": [ { "id": "x", "effects": [ { "target": "unit_morale", "add": 1 } ] } ] }"#;
    let e = validate_errors(&modifier_fixture(bad, None).path);
    assert!(e.contains("modifiers.json") && e.contains("unit_morale"), "{e}");
}

#[test]
fn validate_reports_unknown_modifier_ids() {
    // province_tags から未知の修正値を参照。
    let bad = r#"{ "modifiers": [], "province_tags": { "capital": ["nope"] } }"#;
    let e = validate_errors(&modifier_fixture(bad, None).path);
    assert!(e.contains("`nope`"), "{e}");
    // events.json の add_modifier / remove_modifier から未知の修正値を参照。
    let ev = r#"{ "on_actions": { "on_monthly": [ { "effect": "remove_modifier", "id": "ghost" } ] } }"#;
    let e = validate_errors(&modifier_fixture(GOOD_MODIFIERS, Some(ev)).path);
    assert!(e.contains("on_actions.on_monthly[0]") && e.contains("`ghost`"), "{e}");
}

#[test]
fn validate_reports_unknown_tag_references() {
    // province_tags のタグを持つ州が無い。
    let bad = r#"{ "modifiers": [ { "id": "fort", "effects": [ { "target": "unit_defense", "mult": 0.2 } ] } ],
        "province_tags": { "fortress": ["fort"] } }"#;
    let e = validate_errors(&modifier_fixture(bad, None).path);
    assert!(e.contains("`fortress`"), "{e}");
    // 式から未知のタグを参照。
    let ev = r#"{ "on_actions": { "on_province_controller_changed": [
        { "effect": "if", "limit": "province.tag.fortress", "then": [] } ] } }"#;
    let e = validate_errors(&modifier_fixture(GOOD_MODIFIERS, Some(ev)).path);
    assert!(e.contains("tag.fortress"), "{e}");
}

#[test]
fn run_writes_script_diagnostics_as_json_lines() {
    let ev = r#"{ "on_actions": {
        "on_startup": [ { "effect": "add_modifier", "id": "rally", "days": 1 },
                        { "effect": "add_resource", "amount": "1 / 0" } ] } }"#;
    let dir = modifier_fixture(GOOD_MODIFIERS, Some(ev));
    fs::write(dir.path.join("data/scenario.json"), r#"{ "rules": { "initial_stockpile": 10 } }"#).unwrap();
    let out_file = dir.path.join("diag.jsonl");
    let out = run_cli(&[
        "run",
        "--assets",
        dir.path.to_str().unwrap(),
        "--ticks",
        "48",
        "--json",
        "--diagnostics",
        out_file.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    // BBB は土地を持たず脱落扱いなので、on_startup は AAA だけで走る。
    assert_eq!(report["diagnostics"]["on_action:on_startup"], 1, "{report}");
    assert_eq!(report["diagnostics"]["effect_failed:on_startup"], 1, "{report}");
    assert_eq!(report["events"]["ModifierRemoved"], 1, "1 日で切れる: {report}");
    let text = fs::read_to_string(&out_file).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert_eq!(lines[0]["realm"], "AAA");
    assert_eq!(lines[0]["tick"], 0);
    assert!(lines.iter().any(|l| l["kind"] == "on_action" && l["source"] == "on_startup"));
}
