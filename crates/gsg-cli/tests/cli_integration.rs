//! `gsg-cli` の結合テスト (実バイナリ起動で終了コード・標準出力/エラー・リプレイ往復を検証)。

use std::fs;
use std::io;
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

fn copy_dir_all(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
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

fn assert_hex16(v: &Value, field: &str) {
    let s = v.as_str().unwrap_or_else(|| panic!("{field} が文字列ではない: {v:?}"));
    assert!(s.starts_with("0x"), "{field} が 0x で始まらない: {s}");
    assert_eq!(s.len(), 18, "{field} が 0x+16 桁ではない: {s}");
    assert!(
        s[2..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "{field} に小文字 hex 以外が含まれる: {s}"
    );
}

#[test]
fn run_48_ticks_twice_produces_identical_json_and_replays_cleanly() {
    let tmp = TempDir::new("gsg_cli_48");
    let replay_file = tmp.path.join("replay_48.json");
    let assets = assets_dir();
    let assets_s = assets.to_str().unwrap();
    let replay_s = replay_file.to_str().unwrap();

    let out1 = run_cli(&[
        "run",
        "--assets",
        assets_s,
        "--ticks",
        "48",
        "--checksum-every",
        "24",
        "--json",
    ]);
    assert_eq!(out1.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out1.stderr));

    let out2 = run_cli(&[
        "run",
        "--assets",
        assets_s,
        "--ticks",
        "48",
        "--checksum-every",
        "24",
        "--replay-out",
        replay_s,
        "--json",
    ]);
    assert_eq!(out2.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out2.stderr));
    assert_eq!(out1.stdout, out2.stdout, "2 回の実行結果が完全一致すること");

    let json: Value = serde_json::from_slice(&out1.stdout).unwrap();
    assert_hex16(&json["data_hash"], "data_hash");
    assert_eq!(json["seed"], 0);
    assert_eq!(json["start"]["tick"], 0);
    assert_eq!(json["start"]["date"], "1936-01-01 00:00");
    assert_eq!(json["end"]["tick"], 48);
    assert_eq!(json["end"]["date"], "1936-01-03 00:00");
    assert_hex16(&json["end"]["state_hash"], "end.state_hash");

    let checksums = json["checksums"].as_array().unwrap();
    assert_eq!(checksums.len(), 2);
    assert_eq!(checksums[0]["tick"], 24);
    assert_hex16(&checksums[0]["state_hash"], "checksums[0].state_hash");
    assert_eq!(checksums[1]["tick"], 48);
    assert_eq!(checksums[1]["state_hash"], json["end"]["state_hash"]);
    assert_eq!(json["applied"].as_array().unwrap().len(), 0);
    assert_eq!(json["rejected"].as_array().unwrap().len(), 0);
    assert_eq!(json["events"]["DayChanged"], 2);

    // replay-out したファイルを replay に渡して一致 (終了コード 0)。
    let rep = run_cli(&["replay", "--assets", assets_s, "--replay", replay_s, "--json"]);
    assert_eq!(rep.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&rep.stderr));
    let rep_json: Value = serde_json::from_slice(&rep.stdout).unwrap();
    assert_eq!(rep_json["ok"], true);
    assert_eq!(rep_json["actual_end_state_hash"], json["end"]["state_hash"]);
}

#[test]
fn ticks_zero_with_cmd_updates_end_state_hash_without_stepping() {
    let tmp = TempDir::new("gsg_cli_t0");
    let replay_file = tmp.path.join("t0.json");
    let assets = assets_dir();
    let assets_s = assets.to_str().unwrap();
    let replay_s = replay_file.to_str().unwrap();

    let base = run_cli(&["run", "--assets", assets_s, "--ticks", "0", "--json"]);
    assert_eq!(base.status.code(), Some(0));
    let base_json: Value = serde_json::from_slice(&base.stdout).unwrap();

    let with_cmd = run_cli(&[
        "run",
        "--assets",
        assets_s,
        "--ticks",
        "0",
        "--cmd",
        "setowner 6 EJP",
        "--replay-out",
        replay_s,
        "--json",
    ]);
    assert_eq!(with_cmd.status.code(), Some(0));
    let cmd_json: Value = serde_json::from_slice(&with_cmd.stdout).unwrap();

    assert_eq!(cmd_json["end"]["tick"], 0);
    assert_ne!(
        cmd_json["end"]["state_hash"], base_json["end"]["state_hash"],
        "--ticks 0 でもコマンド結果が end.state_hash に反映される"
    );
    assert_eq!(cmd_json["applied"].as_array().unwrap().len(), 1);
    assert_eq!(cmd_json["applied"][0]["tick"], 0);
    assert_eq!(cmd_json["applied"][0]["line"], "setowner 6 EJP");
    assert_eq!(cmd_json["events"]["StateOwnerChanged"], 1);

    let rep = run_cli(&["replay", "--assets", assets_s, "--replay", replay_s]);
    assert_eq!(rep.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&rep.stderr));
}

#[test]
fn cmd_sorting_preserves_tick_then_cli_order_and_replays() {
    let tmp = TempDir::new("gsg_cli_order");
    let replay_a = tmp.path.join("order_a.json");
    let assets = assets_dir();
    let assets_s = assets.to_str().unwrap();

    // 順不同に指定。tick 10 では先に EJP、次に KYU の順に適用されるため最後は KYU 所有になる。
    let out_a = run_cli(&[
        "run",
        "--assets",
        assets_s,
        "--ticks",
        "10",
        "--cmd",
        "@10 setowner 6 EJP",
        "--cmd",
        "setowner 1 WJP",
        "--cmd",
        "@10 setowner 6 KYU",
        "--replay-out",
        replay_a.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(out_a.status.code(), Some(0));
    let json_a: Value = serde_json::from_slice(&out_a.stdout).unwrap();
    let applied_a = json_a["applied"].as_array().unwrap();
    assert_eq!(applied_a[0]["tick"], 0);
    assert_eq!(applied_a[0]["line"], "setowner 1 WJP");
    assert_eq!(applied_a[1]["tick"], 10);
    assert_eq!(applied_a[1]["line"], "setowner 6 EJP");
    assert_eq!(applied_a[2]["tick"], 10);
    assert_eq!(applied_a[2]["line"], "setowner 6 KYU");

    // 同じ tick 10 の順序を入れ替えると最後は EJP 所有になり state_hash が変わる。
    let out_b = run_cli(&[
        "run",
        "--assets",
        assets_s,
        "--ticks",
        "10",
        "--cmd",
        "@10 setowner 6 KYU",
        "--cmd",
        "setowner 1 WJP",
        "--cmd",
        "@10 setowner 6 EJP",
        "--json",
    ]);
    assert_eq!(out_b.status.code(), Some(0));
    let json_b: Value = serde_json::from_slice(&out_b.stdout).unwrap();
    assert_ne!(json_a["end"]["state_hash"], json_b["end"]["state_hash"]);

    let rep = run_cli(&[
        "replay",
        "--assets",
        assets_s,
        "--replay",
        replay_a.to_str().unwrap(),
    ]);
    assert_eq!(rep.status.code(), Some(0));
}

#[test]
fn exit_codes_cover_arg_load_strict_reject_and_replay_mismatch() {
    let tmp = TempDir::new("gsg_cli_codes");
    let assets = assets_dir();
    let assets_s = assets.to_str().unwrap();

    // Exit 1: 引数エラー (範囲外 tick / 不正な @tick / 未知オプション) およびロードエラー
    for bad in [
        &["run", "--assets", assets_s, "--ticks", "5", "--cmd", "@6 setowner 6 EJP"][..],
        &["run", "--assets", assets_s, "--ticks", "5", "--cmd", "@abc setowner 6 EJP"][..],
        &["run", "--assets", assets_s, "--ticks", "5", "--unknown"][..],
        &["run", "--assets", tmp.path.to_str().unwrap(), "--ticks", "5"][..],
    ] {
        let out = run_cli(bad);
        assert_eq!(out.status.code(), Some(1), "{bad:?}");
    }

    // 非 strict: 失敗コマンドと Query は rejected に入り、成功分だけで継続・replay できる (終了 0)
    let replay_mixed = tmp.path.join("mixed.json");
    let non_strict = run_cli(&[
        "run",
        "--assets",
        assets_s,
        "--ticks",
        "5",
        "--cmd",
        "@0 setowner 6 EJP",
        "--cmd",
        "@2 hash",
        "--cmd",
        "@3 setowner 999 EJP",
        "--replay-out",
        replay_mixed.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(non_strict.status.code(), Some(0));
    let mixed_json: Value = serde_json::from_slice(&non_strict.stdout).unwrap();
    assert_eq!(mixed_json["applied"].as_array().unwrap().len(), 1);
    let rejected = mixed_json["rejected"].as_array().unwrap();
    assert_eq!(rejected.len(), 2);
    assert_eq!(rejected[0]["tick"], 2);
    assert_eq!(rejected[0]["line"], "hash");
    assert_eq!(rejected[1]["tick"], 3);
    assert_eq!(rejected[1]["line"], "setowner 999 EJP");

    let rep_ok = run_cli(&[
        "replay",
        "--assets",
        assets_s,
        "--replay",
        replay_mixed.to_str().unwrap(),
    ]);
    assert_eq!(rep_ok.status.code(), Some(0));

    // Exit 2: --strict 時に Query や無効コマンドが拒否される
    for rejected_cmd in ["hash", "setowner 999 EJP"] {
        let strict_out = run_cli(&[
            "run",
            "--assets",
            assets_s,
            "--ticks",
            "5",
            "--cmd",
            rejected_cmd,
            "--strict",
            "--json",
        ]);
        assert_eq!(strict_out.status.code(), Some(2), "{rejected_cmd}");
        let strict_json: Value = serde_json::from_slice(&strict_out.stdout).unwrap();
        assert_eq!(strict_json["rejected"].as_array().unwrap().len(), 1);
    }

    // Exit 3: end_state_hash 改ざんによる不一致
    let tampered_replay = tmp.path.join("tampered.json");
    let raw = fs::read_to_string(&replay_mixed).unwrap();
    let mut val: Value = serde_json::from_str(&raw).unwrap();
    val["end_state_hash"] = Value::String("0x0000000000000000".to_string());
    fs::write(&tampered_replay, serde_json::to_string_pretty(&val).unwrap()).unwrap();
    let mismatch_hash = run_cli(&[
        "replay",
        "--assets",
        assets_s,
        "--replay",
        tampered_replay.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(mismatch_hash.status.code(), Some(3));
    let mismatch_json: Value = serde_json::from_slice(&mismatch_hash.stdout).unwrap();
    assert_eq!(mismatch_json["ok"], false);

    // Exit 3: アセットを一時コピーして 1 か所変えると data_hash 不一致を検出
    let modified_assets = tmp.path.join("assets_copy");
    copy_dir_all(&assets, &modified_assets).unwrap();
    let states_path = modified_assets.join("data").join("states.json");
    let states_text = fs::read_to_string(&states_path).unwrap();
    let updated_states = states_text.replacen("\"北海道\"", "\"北海道・改\"", 1);
    assert_ne!(states_text, updated_states);
    fs::write(&states_path, updated_states).unwrap();

    let mismatch_data = run_cli(&[
        "replay",
        "--assets",
        modified_assets.to_str().unwrap(),
        "--replay",
        replay_mixed.to_str().unwrap(),
    ]);
    assert_eq!(mismatch_data.status.code(), Some(3));
}

/// M3b: `war` → `move` で敵地 (三重県 24) を占領し、出力の再現性とリプレイ往復を確かめる。
/// `assets/data/units.json` のユニット 1 は東日本連邦 (EJP) の愛知県 (23) にいる。
#[test]
fn war_and_move_occupy_enemy_province_deterministically_and_replay() {
    let tmp = TempDir::new("gsg_cli_war");
    let replay_file = tmp.path.join("war.json");
    let assets = assets_dir();
    let assets_s = assets.to_str().unwrap();
    let replay_s = replay_file.to_str().unwrap();
    let args = |replay: Option<&str>| {
        let mut v = vec![
            "run",
            "--assets",
            assets_s,
            "--ticks",
            "48",
            "--checksum-every",
            "12",
            "--cmd",
            "@0 war EJP WJP",
            "--cmd",
            "@0 move 1 24",
            // 48 tick 後に同じ占領を指定すると「変更なし」になる = 既に EJP が占領している。
            "--cmd",
            "@48 setcontroller 24 EJP",
            "--dump-units",
            "--json",
        ];
        if let Some(r) = replay {
            v.extend(["--replay-out", r]);
        }
        v.into_iter().map(String::from).collect::<Vec<_>>()
    };
    let run = |replay: Option<&str>| {
        let a = args(replay);
        let refs: Vec<&str> = a.iter().map(String::as_str).collect();
        run_cli(&refs)
    };

    let out1 = run(None);
    assert_eq!(out1.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out1.stderr));
    let out2 = run(Some(replay_s));
    assert_eq!(out2.status.code(), Some(0));
    assert_eq!(out1.stdout, out2.stdout, "同じ入力の 2 回の実行で出力が完全一致");

    let json: Value = serde_json::from_slice(&out1.stdout).unwrap();
    assert_eq!(json["rejected"].as_array().unwrap().len(), 0, "{json}");
    assert_eq!(json["events"]["WarDeclared"], 1);
    assert_eq!(json["events"]["UnitMoved"], 1);
    assert_eq!(json["events"]["UnitArrived"], 1);
    assert_eq!(json["events"]["ProvinceControllerChanged"], 1);
    let applied = json["applied"].as_array().unwrap();
    assert!(
        applied[2]["message"].as_str().unwrap().contains("変更なし"),
        "{}",
        applied[2]
    );
    let units = json["end"]["units"].as_array().unwrap();
    assert_eq!(units.len(), 8);
    assert_eq!(units[0]["id"], 1);
    assert_eq!(units[0]["owner"], "EJP");
    assert_eq!(units[0]["location"], 24);
    assert_eq!(units[0]["moving_to"], Value::Null);
    assert_eq!(json["checksums"].as_array().unwrap().len(), 4);

    // --dump-units なしでは units を出さない。
    let plain = run_cli(&["run", "--assets", assets_s, "--ticks", "1", "--json"]);
    let plain_json: Value = serde_json::from_slice(&plain.stdout).unwrap();
    assert!(plain_json["end"].get("units").is_none());

    let rep = run_cli(&["replay", "--assets", assets_s, "--replay", replay_s, "--json"]);
    assert_eq!(rep.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&rep.stderr));
    let rep_json: Value = serde_json::from_slice(&rep.stdout).unwrap();
    assert_eq!(rep_json["ok"], true);
    assert_eq!(rep_json["actual_end_state_hash"], json["end"]["state_hash"]);
    let log: Value = serde_json::from_str(&fs::read_to_string(&replay_file).unwrap()).unwrap();
    let kinds: Vec<&str> = log["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["cmd"]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["declare_war", "move_unit", "set_controller"]);
}

/// M3c: 日本地図で `war EJP WJP` → EJP ユニット 1 (愛知) を WJP ユニット 4 のいる大阪 (27) へ。
/// tick 47 に戦闘が始まり、既定ルール・seed 0 では tick 124 に防御側の勝ち (攻撃側が退却) で決着する。
/// 2 回の実行で出力が一致し、`--replay-out` → `replay` が成功する。
#[test]
fn japan_battle_runs_deterministically_and_replays() {
    let tmp = TempDir::new("gsg_cli_battle");
    let assets = assets_dir();
    let assets = assets.to_str().unwrap();
    let run = |ticks: &str, replay: Option<&Path>| {
        let mut args = vec![
            "run", "--assets", assets, "--ticks", ticks, "--cmd", "@0 war EJP WJP", "--cmd",
            "@0 move 1 27", "--dump-units", "--dump-battles", "--json",
        ];
        let path;
        if let Some(p) = replay {
            path = p.to_str().unwrap().to_string();
            args.push("--replay-out");
            args.push(&path);
        }
        let out = run_cli(&args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        out.stdout
    };

    // 戦闘中 (tick 60): 攻撃側は奈良 (29) に留まり、大阪へ向かう移動を保持している。
    let mid: Value = serde_json::from_slice(&run("60", None)).unwrap();
    let battles = mid["end"]["battles"].as_array().unwrap();
    assert_eq!(battles.len(), 1, "{mid}");
    assert_eq!(battles[0]["province"], 27);
    assert_eq!(battles[0]["attackers"], serde_json::json!([1]));
    assert_eq!(battles[0]["defenders"], serde_json::json!([4]));
    assert_eq!(battles[0]["start_tick"], 47);
    let unit1 = &mid["end"]["units"][0];
    assert_eq!(unit1["moving_to"], 27);
    assert_ne!(unit1["strength"], "100");

    let before: Value = serde_json::from_slice(&run("123", None)).unwrap();
    assert_eq!(before["end"]["battles"].as_array().unwrap().len(), 1);
    let replay1 = tmp.path.join("battle1.json");
    let replay2 = tmp.path.join("battle2.json");
    let out1 = run("200", Some(&replay1));
    let out2 = run("200", Some(&replay2));
    assert_eq!(out1, out2);
    assert_eq!(fs::read(&replay1).unwrap(), fs::read(&replay2).unwrap());
    let end: Value = serde_json::from_slice(&out1).unwrap();
    assert!(end["end"]["battles"].as_array().unwrap().is_empty());
    assert_eq!(end["events"]["BattleStarted"], 1);
    assert_eq!(end["events"]["BattleEnded"], 1);
    assert_eq!(end["events"]["UnitRetreated"], 1);
    assert_eq!(end["end"]["units"][0]["moving_to"], Value::Null);
    assert_eq!(end["end"]["units"][0]["location"], 29);

    let rep = run_cli(&["replay", "--assets", assets, "--replay", replay1.to_str().unwrap()]);
    assert!(rep.status.success(), "{}", String::from_utf8_lossy(&rep.stderr));
    assert!(String::from_utf8_lossy(&rep.stdout).starts_with("REPLAY OK"));
}

/// M4a Step 1: 日本地図の戦闘中 (tick 60) に `--save-out` → `--load` で続きを実行すると、
/// 止めずに 200 tick 実行した場合と `end_state_hash` が一致する (戦闘の決着 tick 124 と日付境界をまたぐ)。
#[test]
fn save_out_then_load_continues_like_an_uninterrupted_run() {
    let tmp = TempDir::new("gsg_cli_save");
    let assets = assets_dir();
    let assets = assets.to_str().unwrap();
    let save1 = tmp.path.join("s60.json");
    let save2 = tmp.path.join("s60_again.json");
    let replay = tmp.path.join("after_load.json");
    let (save1_s, save2_s, replay_s) = (
        save1.to_str().unwrap(),
        save2.to_str().unwrap(),
        replay.to_str().unwrap(),
    );
    let cmds = ["--cmd", "@0 war EJP WJP", "--cmd", "@0 move 1 27"];
    let json_of = |args: &[&str]| -> Value {
        let out = run_cli(args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    };

    let mut straight_args = vec!["run", "--assets", assets, "--ticks", "200", "--json"];
    straight_args.extend(cmds);
    let straight = json_of(&straight_args);

    let mut first_args = vec!["run", "--assets", assets, "--ticks", "60", "--json", "--save-out", save1_s];
    first_args.extend(cmds);
    let first = json_of(&first_args);
    assert_eq!(first["end"]["tick"], 60);

    let save: Value = serde_json::from_slice(&fs::read(&save1).unwrap()).unwrap();
    assert_eq!(save["tick"], 60);
    assert_eq!(save["battles"].as_array().unwrap().len(), 1, "戦闘中にセーブしている");
    assert_hex16(&save["data_hash"], "data_hash");
    assert_hex16(&save["expected_state_hash"], "expected_state_hash");
    assert_eq!(save["expected_state_hash"], first["end"]["state_hash"]);

    let resumed = json_of(&[
        "run", "--assets", assets, "--load", save1_s, "--ticks", "140", "--json", "--dump-battles",
        "--replay-out", replay_s,
    ]);
    assert_eq!(resumed["seed"], Value::Null, "--load 時は reseed しない");
    assert_eq!(resumed["start"]["tick"], 60);
    assert_eq!(resumed["end"]["tick"], 200);
    assert_eq!(resumed["end"]["state_hash"], straight["end"]["state_hash"]);
    assert!(resumed["end"]["battles"].as_array().unwrap().is_empty(), "戦闘はロード後に決着した");
    assert_eq!(resumed["events"]["BattleEnded"], 1);
    let log: Value = serde_json::from_slice(&fs::read(&replay).unwrap()).unwrap();
    assert_eq!(log["start_tick"], 60, "--load 時のリプレイの start_tick はセーブの tick");
    assert_eq!(log["end_tick"], 200);

    // ロードして 0 tick でセーブし直すと同じファイルになる。
    json_of(&["run", "--assets", assets, "--load", save1_s, "--ticks", "0", "--json", "--save-out", save2_s]);
    assert_eq!(fs::read(&save1).unwrap(), fs::read(&save2).unwrap());

    // --cmd の tick はセーブの tick 以降でなければならない。
    let early = run_cli(&["run", "--assets", assets, "--load", save1_s, "--ticks", "10", "--cmd", "@0 war EJP WJP"]);
    assert_eq!(early.status.code(), Some(1));

    // 人間向け出力でも seed がセーブ由来であることを示す。
    let human = run_cli(&["run", "--assets", assets, "--load", save1_s, "--ticks", "1"]);
    assert!(human.status.success());
    let stdout = String::from_utf8_lossy(&human.stdout);
    assert!(stdout.contains("seed: (セーブデータ"), "{stdout}");
    assert!(stdout.contains("start: tick 60"), "{stdout}");
}

#[test]
fn load_rejects_missing_tampered_and_foreign_saves() {
    let tmp = TempDir::new("gsg_cli_save_err");
    let assets = assets_dir();
    let assets_s = assets.to_str().unwrap();
    let save = tmp.path.join("s.json");
    let save_s = save.to_str().unwrap();
    let out = run_cli(&[
        "run", "--assets", assets_s, "--ticks", "30", "--cmd", "@0 war EJP WJP", "--cmd",
        "@0 move 1 27", "--save-out", save_s,
    ]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let stderr_of = |args: &[&str]| -> String {
        let out = run_cli(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty());
        String::from_utf8_lossy(&out.stderr).into_owned()
    };

    // ファイルが無い。
    let missing = tmp.path.join("nope.json");
    let err = stderr_of(&["run", "--assets", assets_s, "--load", missing.to_str().unwrap(), "--ticks", "1"]);
    assert!(err.contains("読み込めません"), "{err}");

    // --load と --seed は併用できない。
    let err = stderr_of(&["run", "--assets", assets_s, "--load", save_s, "--seed", "1", "--ticks", "1"]);
    assert!(err.contains("--seed"), "{err}");

    // 改ざん: ユニットの兵力を書き換えると state_hash 不一致。
    let mut value: Value = serde_json::from_slice(&fs::read(&save).unwrap()).unwrap();
    value["units"][0]["strength"] = "1".into();
    let tampered = tmp.path.join("tampered.json");
    fs::write(&tampered, value.to_string()).unwrap();
    let err = stderr_of(&["run", "--assets", assets_s, "--load", tampered.to_str().unwrap(), "--ticks", "1"]);
    assert!(err.contains("state hash mismatch"), "{err}");

    // 未知のフィールドは JSON 解析で拒否。
    let mut value: Value = serde_json::from_slice(&fs::read(&save).unwrap()).unwrap();
    value["map"] = "japan".into();
    let unknown = tmp.path.join("unknown.json");
    fs::write(&unknown, value.to_string()).unwrap();
    let err = stderr_of(&["run", "--assets", assets_s, "--load", unknown.to_str().unwrap(), "--ticks", "1"]);
    assert!(err.contains("JSON 解析に失敗"), "{err}");

    // アセットを 1 か所変えると data_hash 不一致。
    let modified_assets = tmp.path.join("assets_copy");
    copy_dir_all(&assets, &modified_assets).unwrap();
    let states_path = modified_assets.join("data").join("states.json");
    let states_text = fs::read_to_string(&states_path).unwrap();
    let updated_states = states_text.replacen("\"北海道\"", "\"北海道・改\"", 1);
    assert_ne!(states_text, updated_states);
    fs::write(&states_path, updated_states).unwrap();
    let err = stderr_of(&[
        "run", "--assets", modified_assets.to_str().unwrap(), "--load", save_s, "--ticks", "1",
    ]);
    assert!(err.contains("data hash mismatch"), "{err}");
}

/// M4a Step 3: 資源・編成・勝敗のルールを足したアセットの一時コピーで、`recruit` と `--dump-realms` と
/// 決着 (`max_days`) を確かめる。2 回の実行で出力が一致し、リプレイも一致する。
#[test]
fn resources_recruit_and_match_outcome_are_reported_and_replay() {
    let tmp = TempDir::new("gsg_cli_economy");
    let assets = tmp.path.join("assets");
    copy_dir_all(&assets_dir(), &assets).unwrap();
    fs::write(
        assets.join("data/scenario.json"),
        r#"{
  "start": { "year": 1936, "month": 1, "day": 1, "hour": 0 },
  "tick_unit": "hour",
  "labels": { "realm": "国家", "state": "地方", "province": "県", "resource": "物資" },
  "rules": { "initial_stockpile": 20, "base_daily_income": 1, "province_daily_income": 0.5,
             "max_stockpile": 30, "recruit_cost": 15, "recruit_initial_strength": 50,
             "victory_land_ratio": 0.9, "max_days": 3 }
}"#,
    )
    .unwrap();
    let assets_s = assets.to_str().unwrap();
    let replay = tmp.path.join("eco_replay.json");
    let replay_s = replay.to_str().unwrap();
    let run = |extra: &[&str]| {
        let mut args = vec![
            "run", "--assets", assets_s, "--ticks", "80", "--cmd", "@0 recruit EJP 23", "--cmd",
            "@1 recruit EJP 23", "--dump-realms", "--json",
        ];
        args.extend_from_slice(extra);
        let out = run_cli(&args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        out.stdout
    };
    let first = run(&["--replay-out", replay_s]);
    assert_eq!(first, run(&[]), "同じ入力なら出力も同じ");
    let v: Value = serde_json::from_slice(&first).unwrap();

    // 1 回目は成功 (20 → 5)、2 回目は資源不足で拒否。
    assert_eq!(v["applied"].as_array().unwrap().len(), 1, "{v}");
    let rejected = v["rejected"].as_array().unwrap();
    assert_eq!(rejected.len(), 1);
    assert!(rejected[0]["error"].as_str().unwrap().contains("資源が足りません"), "{v}");
    assert_eq!(v["events"]["UnitRecruited"], 1);
    assert_eq!(v["events"]["MatchEnded"], 1);

    let realms = v["end"]["realms"].as_array().unwrap();
    assert_eq!(realms.len(), 3);
    let ejp = &realms[0];
    assert_eq!(ejp["tag"], "EJP");
    assert_eq!(ejp["parent"], Value::Null);
    assert_eq!(ejp["units"], 4, "初期 3 + 編成 1");
    let land = ejp["controlled_land"].as_u64().unwrap();
    assert!(land > 0);
    // 5 + 3 日ぶんの収入 (1 + 0.5 × 支配数)、上限 30。
    let income = 1.0 + 0.5 * land as f64;
    let expected = (5.0 + 3.0 * income).min(30.0);
    assert_eq!(ejp["stockpile"].as_str().unwrap().parse::<f64>().unwrap(), expected);
    assert!(ejp["side_land_ratio"].as_str().is_some());

    // max_days = 3 で 3 日目 (tick 72) に決着。勝者は支配率が最も高い陣営。
    let m = &v["end"]["match_outcome"];
    assert_eq!(m["reason"], "time_limit", "{v}");
    assert_eq!(m["tick"], 72);
    let best = realms
        .iter()
        .max_by(|a, b| {
            a["controlled_land"]
                .as_u64()
                .cmp(&b["controlled_land"].as_u64())
                .then_with(|| b["id"].as_u64().cmp(&a["id"].as_u64()))
        })
        .unwrap();
    assert_eq!(m["winner"], best["tag"]);

    let out = run_cli(&["replay", "--assets", assets_s, "--replay", replay_s]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // 新ルールのない assets/ では realms の資源は 0、決着もしない。
    let out = run_cli(&["run", "--assets", assets_dir().to_str().unwrap(), "--ticks", "48", "--dump-realms", "--json"]);
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["end"]["realms"].as_array().unwrap().iter().all(|r| r["stockpile"] == "0"));
    assert!(v["end"].get("match_outcome").is_none());
}

#[test]
fn ai_all_match_is_decided_deterministically_and_replays() {
    let tmp = TempDir::new("gsg_cli_ai");
    let assets = tmp.path.join("assets");
    copy_dir_all(&assets_dir(), &assets).unwrap();
    fs::write(
        assets.join("data/scenario.json"),
        r#"{
  "seed": 7,
  "rules": { "initial_stockpile": 100, "max_stockpile": 1000, "base_daily_income": 2,
             "province_daily_income": 1, "reinforce_cost_per_strength": "0.2",
             "recruit_cost": 60, "recruit_initial_strength": 60,
             "victory_land_ratio": "0.75", "max_days": 720, "ai_declare_war": true }
}"#,
    )
    .unwrap();
    let assets_s = assets.to_str().unwrap();
    let replay = tmp.path.join("ai_replay.json");
    let replay_s = replay.to_str().unwrap();
    let run = |extra: &[&str]| {
        let mut args = vec!["run", "--assets", assets_s, "--ticks", "8760", "--dump-realms", "--json"];
        args.extend_from_slice(extra);
        let out = run_cli(&args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        out.stdout
    };
    let first = run(&["--ai-all", "--replay-out", replay_s]);
    assert_eq!(first, run(&["--ai-all"]), "同じシードなら出力も同じ");
    let v: Value = serde_json::from_slice(&first).unwrap();
    assert!(v["end"]["match_outcome"]["winner"].is_string(), "AI どうしの対局が決着する: {v}");
    assert_eq!(v["events"]["RealmAiChanged"], 3);
    assert!(v["events"].get("AiCommandFailed").is_none(), "AI のコマンドは拒否されない: {v}");
    assert!(v["events"]["WarDeclared"].as_u64().unwrap() > 0);
    assert!(v["end"]["realms"].as_array().unwrap().iter().all(|r| r["ai"] == true));
    let applied: Vec<&str> =
        v["applied"].as_array().unwrap().iter().map(|a| a["line"].as_str().unwrap()).collect();
    assert_eq!(applied, ["ai EJP on", "ai WJP on", "ai KYU on"]);

    // リプレイには SetRealmAi だけが残り、再生で同じ end_state_hash になる。
    let log: Value = serde_json::from_str(&fs::read_to_string(&replay).unwrap()).unwrap();
    let cmds = log["commands"].as_array().unwrap();
    assert_eq!(cmds.len(), 3);
    assert!(cmds.iter().all(|c| c["cmd"]["kind"] == "set_realm_ai" && c["tick"] == 0));
    assert_eq!(log["end_state_hash"], v["end"]["state_hash"]);
    let out = run_cli(&["replay", "--assets", assets_s, "--replay", replay_s]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // --player: その陣営以外が AI。存在しないタグはエラー。
    let out = run_cli(&["run", "--assets", assets_s, "--ticks", "0", "--player", "wjp", "--dump-realms", "--json"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let ai: Vec<(&str, bool)> = v["end"]["realms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["tag"].as_str().unwrap(), r["ai"].as_bool().unwrap()))
        .collect();
    assert_eq!(ai, [("EJP", true), ("WJP", false), ("KYU", true)]);
    let out = run_cli(&["run", "--assets", assets_s, "--ticks", "0", "--player", "ZZZ"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("ZZZ"));
}

/// M4b-1: `--dump-ai` は AI の判断を JSON Lines で書き、`state_hash` は書かない実行と同じ。
#[test]
fn dump_ai_writes_json_lines_without_changing_the_run() {
    let tmp = TempDir::new("gsg_cli_dump_ai");
    let a = prototype_dir();
    let a = a.to_str().unwrap();
    let dump = tmp.path.join("ai.jsonl");
    let dump_s = dump.to_str().unwrap();
    let run = |extra: &[&str]| {
        let mut args = vec!["run", "--assets", a, "--ticks", "720", "--ai-all", "--json"];
        args.extend_from_slice(extra);
        let out = run_cli(&args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        v["end"]["state_hash"].clone()
    };
    assert_eq!(run(&["--dump-ai", dump_s]), run(&[]));
    let text = fs::read_to_string(&dump).unwrap();
    let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    // prototype は 4 陣営 × 30 日 (滅んだ陣営は判断しないので最大で 120 行)。
    assert!(!lines.is_empty() && lines.len() <= 120, "{}", lines.len());
    assert!(lines.iter().all(|l| l["realm"].is_string() && l["recruit"]["reason"].is_string()));
    assert!(lines.iter().any(|l| l["war"]["declared"].is_string()), "30 日のうちに宣戦がある");
    let out = run_cli(&["run", "--assets", a, "--ticks", "1", "--dump-ai", ""]);
    assert_eq!(out.status.code(), Some(1));
}

/// M4b-1: `--eval` は終了時に式を評価して `end.evals` に値かエラーを出す (状態は変えない)。
#[test]
fn eval_option_reports_values_and_errors_at_the_end() {
    let a = prototype_dir();
    let a = a.to_str().unwrap();
    let base = run_cli(&["run", "--assets", a, "--ticks", "24", "--json"]);
    let out = run_cli(&[
        "run", "--assets", a, "--ticks", "24", "--json",
        "--eval", "sum(realms, realm.strength)",
        "--eval", "@EJP: realm.land_count",
        "--eval", "1 / 0",
    ]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let b: Value = serde_json::from_slice(&base.stdout).unwrap();
    assert_eq!(v["end"]["state_hash"], b["end"]["state_hash"]);
    assert!(b["end"].get("evals").is_none());
    let evals = v["end"]["evals"].as_array().unwrap();
    assert_eq!(evals.len(), 3);
    // AI を有効にしていないので編成も戦闘も無く、総兵力は units.json の初期配置の合計。
    let units: Value =
        serde_json::from_str(&fs::read_to_string(prototype_dir().join("data/units.json")).unwrap()).unwrap();
    let initial: u64 = units.as_array().unwrap().iter().map(|u| u["strength"].as_u64().unwrap()).sum();
    assert_eq!(evals[0]["value"], initial.to_string());
    assert!(evals[1]["value"].as_str().unwrap().parse::<u32>().unwrap() > 0);
    assert!(evals[2]["error"].as_str().unwrap().contains("division by zero"));
}

fn prototype_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype")
}

/// M4c-1: `observe` の JSON は 2 回の実行でバイト単位に一致し、各局の `end_state_hash` は
/// `run --seed <s> --ai-all --ticks <end_tick - start_tick>` の最終ハッシュと一致する。
#[test]
fn observe_is_deterministic_and_matches_run_end_state_hash() {
    let assets = prototype_dir();
    let a = assets.to_str().unwrap();
    let out1 = run_cli(&["observe", "--assets", a, "--seeds", "3..5", "--json"]);
    let out2 = run_cli(&["observe", "--assets", a, "--seeds", "3..5", "--json"]);
    assert!(out1.status.success(), "{}", String::from_utf8_lossy(&out1.stderr));
    assert_eq!(out1.stdout, out2.stdout, "observe の出力が再現しない");
    let v: Value = serde_json::from_slice(&out1.stdout).unwrap();
    assert_eq!(v["summary"]["games"], 3);
    assert!(v.get("timing").is_none(), "--timing なしで実行時間を出さない");
    let games = v["games"].as_array().unwrap();
    assert_eq!(games.len(), 3);
    let g = &games[0];
    assert_eq!(g["seed"], 3);
    let ticks = g["end_tick"].as_u64().unwrap() - g["start_tick"].as_u64().unwrap();
    let run = run_cli(&[
        "run", "--assets", a, "--seed", "3", "--ai-all", "--ticks", &ticks.to_string(), "--json",
    ]);
    assert!(run.status.success());
    let rv: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(rv["end"]["state_hash"], g["end_state_hash"]);
    if let Some(w) = g["winner"].as_str() {
        assert_eq!(rv["end"]["match_outcome"]["winner"], w);
    }
    let human = run_cli(&["observe", "--assets", a, "--seeds", "3", "--timing"]);
    assert!(human.status.success());
    let text = String::from_utf8_lossy(&human.stdout);
    assert!(text.contains("勝者:") && text.contains("ms/year"), "{text}");
}

#[test]
fn observe_rejects_bad_arguments() {
    let a = prototype_dir();
    let a = a.to_str().unwrap();
    for args in [
        vec!["observe", "--assets", a],
        vec!["observe", "--assets", a, "--seeds", "5..3"],
        vec!["observe", "--assets", a, "--seeds", "x"],
        vec!["observe", "--assets", a, "--seeds", "1", "--days", "0"],
        vec!["observe", "--assets", a, "--seeds", "1", "--bogus"],
    ] {
        let out = run_cli(&args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
    }
}

/// M4c-2: `--jobs` で並列にしても出力はバイト単位で同じ。イベント・決定の回数と勢力の推移を出し、
/// バランスの基準を外れたら集計を出したうえで終了コード 4 を返す。
#[test]
fn observe_long_run_parallel_timeline_and_checks() {
    let assets = prototype_dir();
    let a = assets.to_str().unwrap();
    let base = ["observe", "--assets", a, "--seeds", "0..5", "--timeline", "60", "--json"];
    let serial = run_cli(&base);
    let mut par_args = base.to_vec();
    par_args.extend(["--jobs", "3"]);
    let parallel = run_cli(&par_args);
    assert!(serial.status.success(), "{}", String::from_utf8_lossy(&serial.stderr));
    assert_eq!(serial.stdout, parallel.stdout, "--jobs で出力が変わった");
    let v: Value = serde_json::from_slice(&serial.stdout).unwrap();
    assert!(v["summary"]["events_fired"].as_object().is_some_and(|m| !m.is_empty()));
    assert!(v["summary"]["decisions_taken"].as_object().is_some_and(|m| !m.is_empty()));
    let g = &v["games"][0];
    let timeline = g["timeline"].as_array().unwrap();
    assert_eq!(timeline[0]["day"], 0);
    assert_eq!(timeline.last().unwrap()["day"], g["end_day"]);
    assert_eq!(timeline[0]["lands"].as_object().unwrap().len(), g["realms"].as_array().unwrap().len());
    // 支配者が変わった回数は県ごとの内訳の合計 (前線が動いた目安。tools/balance_sweep.py が使う)。
    let by_province: u64 = g["captures_by_province"].as_object().unwrap().values().map(|v| v.as_u64().unwrap()).sum();
    assert!(by_province > 0);
    assert_eq!(g["captures"].as_u64(), Some(by_province));

    // どの陣営も 100‰ を超えて勝つので、勝率の基準は外れる。
    let fail = run_cli(&["observe", "--assets", a, "--seeds", "0..5", "--max-win-share", "100", "--json"]);
    assert_eq!(fail.status.code(), Some(4));
    let fv: Value = serde_json::from_slice(&fail.stdout).unwrap();
    assert_eq!(fv["checks"][0]["name"], "max_win_share_permille");
    assert_eq!(fv["checks"][0]["passed"], false);
    let pass = run_cli(&["observe", "--assets", a, "--seeds", "0..5", "--max-win-share", "1000", "--max-errors", "1000000"]);
    assert!(pass.status.success());
    assert!(String::from_utf8_lossy(&pass.stdout).contains("バランスの基準"));
}
