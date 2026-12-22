//! gsg-core の外部結合テスト。
//!
//! - 実アセット(`assets/`)の完全整合性
//! - 実日本マップ上のコマンド状態遷移と LUT 検証
//! - アンチエイリアス混入検知と Staging リロードの安全性
//! - コンソールパーサー / オートコンプリートの網羅検証

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use gsg_core::{
    autocomplete_candidates, help_text, parse_console_line, AdjacencyGraph, CommandError,
    CommandResult, ConsoleAction, EdgeKind, LoadError, MapMode, ParseError, PathResult, Pathfinder,
    ProvinceId, ProvinceKind, Query, RealmId, SimCommand, StateId, World, WorldEvent,
    HIERARCHY_FLAG_OCCUPIED, HIERARCHY_FLAG_SEA, MAX_ADVANCE_TICKS, PROVINCE_FLAG_LAKE,
    PROVINCE_FLAG_SEA,
};
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// ヘルパー
// ---------------------------------------------------------------------------

fn assets_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

fn load_real() -> World {
    World::load_from_dir(assets_dir()).expect("assets の読み込みに失敗")
}

fn cid(world: &World, tag: &str) -> RealmId {
    world
        .realm_by_tag(tag)
        .unwrap_or_else(|| panic!("国タグ {tag} がありません"))
}

/// 1 行をパースして実アセットを対象に適用する (`SimCommand` のみ。app 側コマンドは gsg-app のテストで扱う)。
fn run(world: &mut World, line: &str) -> CommandResult {
    let action = parse_console_line(world, line).unwrap_or_else(|e| panic!("parse `{line}`: {e}"));
    match action {
        ConsoleAction::Sim(cmd) => world
            .apply_command(cmd)
            .unwrap_or_else(|e| panic!("apply `{line}`: {e}")),
        other => panic!("コマンドを期待しましたが {other:?} でした: `{line}`"),
    }
}

fn px(lut: &[u8], id: u16) -> [u8; 4] {
    let i = id as usize * 4;
    [lut[i], lut[i + 1], lut[i + 2], lut[i + 3]]
}

fn pixel_of(world: &World, province: u16) -> (u32, u32) {
    let width = world.map_width as usize;
    let index = world
        .id_grid
        .iter()
        .position(|&id| id == province)
        .unwrap_or_else(|| panic!("プロヴィンス {province} のピクセルがありません"));
    ((index % width) as u32, (index / width) as u32)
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

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// 実アセットを丸ごとコピーした一時ディレクトリ(テスト終了時に削除)。
struct TempAssets {
    dir: PathBuf,
}

impl TempAssets {
    fn new() -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("gsg_it_{}_{}", std::process::id(), n));
        let _ = fs::remove_dir_all(&dir);
        copy_dir_all(&assets_dir(), &dir).expect("一時アセットのコピーに失敗");
        TempAssets { dir }
    }

    fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for TempAssets {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

// ---------------------------------------------------------------------------
// 1. 実アセットの完全整合性
// ---------------------------------------------------------------------------

#[test]
fn real_assets_dimensions_and_counts() {
    let world = load_real();
    assert_eq!(world.map_width, 2048);
    assert_eq!(world.map_height, 2048);
    assert_eq!(world.id_grid.len(), 2048 * 2048);
    assert_eq!(world.provinces.len(), 48); // 海 0 + 47 都道府県
    assert_eq!(world.states.len(), 9); // 海 0 + 8 地方
    assert_eq!(world.realms.len(), 4); // NONE + EJP / WJP / KYU
    assert_eq!(world.realms[0].tag, "NONE");
    assert_eq!(world.provinces[0].id, ProvinceId(0));
    assert_eq!(world.states[0].id, StateId(0));
    assert_eq!(world.sea_rgb, [18, 38, 64]);
}

#[test]
fn real_assets_state_membership() {
    let world = load_real();
    let names: Vec<&str> = world.states.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        &names[1..],
        &[
            "北海道",
            "東北",
            "関東",
            "中部",
            "近畿",
            "中国",
            "四国",
            "九州・沖縄"
        ]
    );
    let counts: Vec<usize> = world.states.iter().skip(1).map(|s| s.provinces.len()).collect();
    assert_eq!(counts, vec![1, 6, 7, 9, 7, 5, 4, 8]);

    // 各都道府県の親ステートが所属リストと一致する。
    for state in world.states.iter().skip(1) {
        for pid in &state.provinces {
            assert_eq!(world.provinces[pid.0 as usize].state_id, Some(state.id));
        }
    }
}

#[test]
fn real_assets_every_province_has_pixels() {
    let world = load_real();
    let mut seen = vec![false; world.provinces.len()];
    for &id in &world.id_grid {
        let index = id as usize;
        if index < seen.len() {
            seen[index] = true;
        }
    }
    assert!(seen[0], "海域ピクセルがありません");
    for (index, present) in seen.iter().enumerate().skip(1) {
        assert!(*present, "プロヴィンス {index} が id_grid に存在しません");
    }
    // 要件で明示されている代表例。
    for id in [13usize, 27, 37, 47] {
        assert!(seen[id], "プロヴィンス {id} が id_grid に存在しません");
    }
}

#[test]
fn pick_province_uv_boundaries_and_roundtrip() {
    let world = load_real();
    assert_eq!(world.pick_province_uv(-0.1, 0.5), ProvinceId(0));
    assert_eq!(world.pick_province_uv(0.5, -0.1), ProvinceId(0));
    assert_eq!(world.pick_province_uv(1.0, 0.5), ProvinceId(0));
    assert_eq!(world.pick_province_uv(0.5, 1.0), ProvinceId(0));
    assert_eq!(world.pick_province_uv(f32::NAN, 0.5), ProvinceId(0));
    assert_eq!(world.pick_province_uv(0.5, f32::NAN), ProvinceId(0));
    assert_eq!(world.pick_province_uv(1.5, 0.5), ProvinceId(0));

    let width = world.map_width as f32;
    let height = world.map_height as f32;
    for id in [13u16, 27, 34, 37, 47] {
        let (x, y) = pixel_of(&world, id);
        let u = (x as f32 + 0.5) / width;
        let v = (y as f32 + 0.5) / height;
        assert_eq!(world.pick_province_uv(u, v), ProvinceId(id));
    }
}

// ---------------------------------------------------------------------------
// 2. 実日本マップ上のコマンド状態遷移 + LUT 検証
// ---------------------------------------------------------------------------

#[test]
fn setcontroller_updates_state_and_luts() {
    let mut world = load_real();
    let ejp = cid(&world, "EJP");
    let wjp = cid(&world, "WJP");
    let ejp_color = world.realms[ejp.0 as usize].color;

    world.lookup_dirty = false;
    run(&mut world, "setcontroller 34 EJP");

    assert!(world.lookup_dirty);
    assert_eq!(world.province_owner(ProvinceId(34)), wjp);
    assert_eq!(world.provinces[34].controller, Some(ejp));

    let primary = world.build_primary_lut(MapMode::Country);
    assert_eq!(px(&primary, 34)[3], 255); // 占領斜線 ON
    assert_eq!(&px(&primary, 34)[..3], &world.realms[wjp.0 as usize].color);
    assert_eq!(px(&primary, 35)[3], 0); // 未占領は斜線 OFF

    let secondary = world.build_secondary_lut();
    assert_eq!(&px(&secondary, 34)[..3], &ejp_color);
    assert_eq!(px(&secondary, 34)[3], 255);

    let hierarchy = world.build_hierarchy_lut();
    let slot = &hierarchy[34 * 4..34 * 4 + 4];
    assert_eq!(slot[3] & HIERARCHY_FLAG_OCCUPIED, HIERARCHY_FLAG_OCCUPIED);
    assert_eq!(slot[1], wjp.0);
    assert_eq!(slot[2], ejp.0);
}

#[test]
fn setowner_keeps_third_party_occupation() {
    let mut world = load_real();
    let ejp = cid(&world, "EJP");
    let kyu = cid(&world, "KYU");

    run(&mut world, "setcontroller 34 EJP");
    run(&mut world, "setowner 6 KYU");

    // 中国地方は九州の所有になるが、広島だけは東日本の占領が維持される。
    assert_eq!(world.state_owner(StateId(6)), kyu);
    assert_eq!(world.provinces[34].controller, Some(ejp));
    for id in [31u16, 32, 33, 35] {
        assert_eq!(world.province_owner(ProvinceId(id)), kyu);
        assert_eq!(world.provinces[id as usize].controller, Some(kyu));
    }
}

#[test]
fn annex_transfers_states_and_provinces() {
    let mut world = load_real();
    let ejp = cid(&world, "EJP");
    let wjp = cid(&world, "WJP");

    let wjp_units: Vec<_> = world
        .units()
        .iter()
        .filter(|u| u.owner == wjp)
        .map(|u| u.id)
        .collect();
    assert_eq!(wjp_units.len(), 3, "units.json の WJP 初期ユニット");

    let result = run(&mut world, "annex WJP EJP");
    let mut expected = vec![WorldEvent::RealmAnnexed {
        target: wjp,
        by: ejp,
        states_transferred: 3,
        provinces_transferred: 16,
    }];
    // 併合は移したプロヴィンスの支配の変化も ID 昇順で出す (`RealmAnnexed` の直後)。
    expected.extend((24u16..=39).map(|id| WorldEvent::ProvinceControllerChanged {
        province: ProvinceId(id),
        old_controller: wjp,
        new_controller: ejp,
    }));
    expected.extend(wjp_units.iter().map(|&unit| WorldEvent::UnitDisbanded { unit }));
    assert_eq!(result.events, expected);
    assert!(world.units().iter().all(|u| u.owner != wjp), "WJP のユニットは解散済み");

    for state in world.states.iter().skip(1) {
        assert_ne!(state.owner, wjp, "ステート {} が WJP 所有のまま", state.id);
    }
    for province in world.provinces.iter().skip(1) {
        assert_ne!(
            province.controller,
            Some(wjp),
            "プロヴィンス {} が WJP 占領のまま",
            province.id
        );
    }
    for id in 24u16..=39 {
        assert_eq!(world.provinces[id as usize].controller, Some(ejp));
    }
}

#[test]
fn map_modes_switch_lut_colors_and_hatching() {
    let mut world = load_real();
    let wjp = cid(&world, "WJP");
    run(&mut world, "setcontroller 34 EJP");
    let before = format!("{world:?}");

    // マップモードは World の外 (gsg-app) にあり、LUT 生成時に引数で渡す。
    let cases = [
        ("country", MapMode::Country),
        ("state", MapMode::State),
        ("province", MapMode::Province),
    ];
    for (name, mode) in cases {
        assert_eq!(mode.as_str(), name);
        let primary = world.build_lookup(mode).primary;

        let expected_rgb = match mode {
            MapMode::Country => world.realms[wjp.0 as usize].color,
            MapMode::State => world.states[6].color,
            MapMode::Province => world.provinces[34].rgb,
        };
        assert_eq!(&px(&primary, 34)[..3], &expected_rgb, "mode {name}");

        for province in world.provinces.iter().skip(1) {
            let expected_alpha = if mode == MapMode::Country && province.id.0 == 34 {
                255
            } else {
                0
            };
            assert_eq!(
                px(&primary, province.id.0)[3],
                expected_alpha,
                "mode {name} / province {}",
                province.id
            );
        }
    }
    assert_eq!(format!("{world:?}"), before, "LUT 生成で World は変化しない");
}

// ---------------------------------------------------------------------------
// 3. アンチエイリアス混入検知 & Staging リロード安全性
// ---------------------------------------------------------------------------

#[test]
fn antialiased_pixel_is_rejected_and_world_is_untouched() {
    let temp = TempAssets::new();
    let mut world = World::load_from_dir(temp.path()).unwrap();
    run(&mut world, "setcontroller 34 EJP");
    let before_debug = format!("{world:?}");
    let before_grid = world.id_grid.clone();

    // PNG の 1 ピクセルだけ未定義の中間色に差し替える。
    let (x, y) = (1500u32, 1500u32);
    let png_path = temp.path().join("map/japan_provinces.png");
    let mut image = image::open(&png_path).unwrap().to_rgb8();
    image.put_pixel(x, y, image::Rgb([1, 2, 3]));
    image.save(&png_path).unwrap();

    match world.reload_from_dir(temp.path()) {
        Err(LoadError::UnknownMapColor {
            x: ex,
            y: ey,
            rgb,
        }) => {
            assert_eq!((ex, ey, rgb), (x, y, [1, 2, 3]));
        }
        other => panic!("UnknownMapColor を期待しましたが {other:?} でした"),
    }

    assert_eq!(format!("{world:?}"), before_debug);
    assert_eq!(world.id_grid, before_grid);
    assert_eq!(world.provinces[34].controller, Some(cid(&world, "EJP")));
}

#[test]
fn broken_json_reload_keeps_world_untouched() {
    let temp = TempAssets::new();
    let mut world = World::load_from_dir(temp.path()).unwrap();
    let before_debug = format!("{world:?}");
    let before_grid = world.id_grid.clone();

    fs::write(temp.path().join("data/states.json"), "[]garbage").unwrap();
    assert!(matches!(
        world.reload_from_dir(temp.path()),
        Err(LoadError::Json { .. })
    ));

    assert_eq!(format!("{world:?}"), before_debug);
    assert_eq!(world.id_grid, before_grid);
}

#[test]
fn successful_reload_preserves_tick_and_marks_dirty() {
    let temp = TempAssets::new();
    let mut world = World::load_from_dir(temp.path()).unwrap();
    world.step_n(48).unwrap();
    world.id_texture_dirty = false;
    world.lookup_dirty = false;

    // 正常な変更(国の色)を加えた JSON を書き込む。
    let realms_path = temp.path().join("data/realms.json");
    let text = fs::read_to_string(&realms_path).unwrap();
    let mut value: Value = serde_json::from_str(&text).unwrap();
    value[0]["color"] = json!([9, 8, 7]);
    fs::write(&realms_path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

    let events = world.reload_from_dir(temp.path()).unwrap();
    assert_eq!(events, vec![WorldEvent::WorldReloaded]);
    assert_eq!(world.clock().tick, 48);
    assert!(world.id_texture_dirty);
    assert!(world.lookup_dirty);
    assert_eq!(world.realms[1].color, [9, 8, 7]);
    assert_eq!(world.provinces.len(), 48);
}

// ---------------------------------------------------------------------------
// 4. コンソールパーサー & オートコンプリート
// ---------------------------------------------------------------------------

#[test]
fn parser_accepts_all_commands_and_aliases() {
    let world = load_real();
    let ejp = cid(&world, "EJP");
    let wjp = cid(&world, "WJP");

    assert_eq!(
        parse_console_line(&world, "info").unwrap(),
        ConsoleAction::Query(Query::Info(None))
    );
    assert_eq!(
        parse_console_line(&world, "info 34").unwrap(),
        ConsoleAction::Query(Query::Info(Some(ProvinceId(34))))
    );

    for line in [
        "setowner 6 EJP",
        "SetOwner 6 ejp",
        "SET_OWNER 6 EjP",
        "   setowner    6     EJP   ",
        "set_owner 6 EJP",
    ] {
        assert_eq!(
            parse_console_line(&world, line).unwrap(),
            ConsoleAction::Sim(SimCommand::SetOwner {
                state: StateId(6),
                realm: ejp
            }),
            "line: {line}"
        );
    }

    for line in [
        "setcontroller 34 EJP",
        "SETCONTROLLER 34 ejp",
        "  set_controller   34   EJP ",
    ] {
        assert_eq!(
            parse_console_line(&world, line).unwrap(),
            ConsoleAction::Sim(SimCommand::SetController {
                province: ProvinceId(34),
                realm: ejp
            }),
            "line: {line}"
        );
    }

    for line in ["annex WJP EJP", "ANNEX wjp ejp", "  annex   WJP   EJP  "] {
        assert_eq!(
            parse_console_line(&world, line).unwrap(),
            ConsoleAction::Sim(SimCommand::Annex {
                target: wjp,
                by: ejp
            }),
            "line: {line}"
        );
    }

    // 表示・再生制御コマンドはコア側パーサーでは未知のコマンド (gsg-app の 1 段目パーサーが処理する)。
    for line in [
        "help", "?", "clear", "cls", "mapmode state", "map_mode province", "reload", "pause",
        "speed 3", "tick 5",
    ] {
        assert!(
            matches!(
                parse_console_line(&world, line),
                Err(ParseError::UnknownCommand { .. })
            ),
            "line: {line}"
        );
    }
}

#[test]
fn parser_rejects_invalid_input() {
    let world = load_real();

    assert_eq!(parse_console_line(&world, ""), Err(ParseError::Empty));
    assert_eq!(parse_console_line(&world, "   \t "), Err(ParseError::Empty));

    assert_eq!(
        parse_console_line(&world, "frobnicate"),
        Err(ParseError::UnknownCommand {
            command: "frobnicate".to_string()
        })
    );

    // 海域 ID 0 の拒否。
    assert_eq!(
        parse_console_line(&world, "setowner 0 EJP"),
        Err(ParseError::UnknownState(StateId(0)))
    );
    assert_eq!(
        parse_console_line(&world, "setcontroller 0 EJP"),
        Err(ParseError::UnknownProvince(ProvinceId(0)))
    );
    assert_eq!(
        parse_console_line(&world, "info 0"),
        Err(ParseError::UnknownProvince(ProvinceId(0)))
    );
    assert_eq!(
        parse_console_line(&world, "  SETOWNER  0  ejp "),
        Err(ParseError::UnknownState(StateId(0)))
    );

    // 存在しない ID。
    assert_eq!(
        parse_console_line(&world, "setowner 99 EJP"),
        Err(ParseError::UnknownState(StateId(99)))
    );
    assert_eq!(
        parse_console_line(&world, "setcontroller 99 EJP"),
        Err(ParseError::UnknownProvince(ProvinceId(99)))
    );
    assert_eq!(
        parse_console_line(&world, "info 99"),
        Err(ParseError::UnknownProvince(ProvinceId(99)))
    );

    // 引数不足。
    for line in [
        "setowner",
        "setowner 6",
        "setcontroller",
        "setcontroller 34",
        "annex",
        "annex WJP",
    ] {
        assert!(
            matches!(
                parse_console_line(&world, line),
                Err(ParseError::MissingArgument { .. })
            ),
            "line: {line}"
        );
    }

    // 引数過剰。
    for line in [
        "info 1 2",
        "setowner 6 EJP x",
        "setcontroller 34 EJP x",
        "annex WJP EJP KYU",
    ] {
        assert!(
            matches!(
                parse_console_line(&world, line),
                Err(ParseError::TooManyArguments { .. })
            ),
            "line: {line}"
        );
    }

    // 数値変換失敗。
    for line in [
        "setowner x EJP",
        "setowner -1 EJP",
        "setcontroller abc EJP",
        "setcontroller -1 EJP",
        "info x",
    ] {
        assert!(
            matches!(
                parse_console_line(&world, line),
                Err(ParseError::InvalidNumber { .. })
            ),
            "line: {line}"
        );
    }

    // 未知の国タグ。
    assert_eq!(
        parse_console_line(&world, "setowner 6 ZZZ"),
        Err(ParseError::UnknownRealmTag("ZZZ".to_string()))
    );
    assert_eq!(
        parse_console_line(&world, "setcontroller 34 ZZZ"),
        Err(ParseError::UnknownRealmTag("ZZZ".to_string()))
    );
    assert_eq!(
        parse_console_line(&world, "annex ZZZ EJP"),
        Err(ParseError::UnknownRealmTag("ZZZ".to_string()))
    );
    assert_eq!(
        parse_console_line(&world, "annex WJP ZZZ"),
        Err(ParseError::UnknownRealmTag("ZZZ".to_string()))
    );
}

#[test]
fn autocomplete_first_token_offers_canonical_commands_only() {
    let world = load_real();
    // コア側が返すのはシミュレーション / 問い合わせコマンドのみ (app 側の分は gsg-app が結合する)。
    let all = vec![
        "adj",
        "ai",
        "ally",
        "annex",
        "battles",
        "buildings",
        "cancel_project",
        "choose",
        "coalition",
        "decide",
        "decisions",
        "disband",
        "eval",
        "hash",
        "info",
        "leave_coalition",
        "move",
        "path",
        "peace",
        "projects",
        "propose",
        "propose_ally",
        "realms",
        "recruit",
        "respond",
        "respond_ally",
        "setcontroller",
        "setowner",
        "setparent",
        "setstrength",
        "setvar",
        "spawn",
        "start_project",
        "stop",
        "unally",
        "units",
        "war",
    ];
    assert_eq!(autocomplete_candidates(&world, ""), all);
    assert_eq!(autocomplete_candidates(&world, "   "), all);
    assert_eq!(
        autocomplete_candidates(&world, "se"),
        vec!["setcontroller", "setowner", "setparent", "setstrength", "setvar"]
    );
    assert_eq!(
        autocomplete_candidates(&world, "setc"),
        vec!["setcontroller"]
    );
    assert_eq!(
        autocomplete_candidates(&world, "s"),
        vec!["setcontroller", "setowner", "setparent", "setstrength", "setvar", "spawn", "start_project", "stop"]
    );
    assert_eq!(autocomplete_candidates(&world, "m"), vec!["move"]);
    assert!(autocomplete_candidates(&world, "zzz").is_empty());

    // エイリアスは第一候補としては返さない。
    for alias in ["set_owner", "set_controller", "map_mode", "?", "cls"] {
        assert!(
            !autocomplete_candidates(&world, "").iter().any(|c| c == alias),
            "alias {alias} should not be offered"
        );
    }
}

#[test]
fn autocomplete_argument_positions() {
    let world = load_real();

    // ステート ID(1..=8)。
    assert_eq!(
        autocomplete_candidates(&world, "setowner "),
        vec![
            "setowner 1",
            "setowner 2",
            "setowner 3",
            "setowner 4",
            "setowner 5",
            "setowner 6",
            "setowner 7",
            "setowner 8"
        ]
    );

    // 国タグ(エイリアス表記を維持)。
    assert_eq!(
        autocomplete_candidates(&world, "setowner 6 "),
        vec!["setowner 6 EJP", "setowner 6 KYU", "setowner 6 WJP"]
    );
    assert_eq!(
        autocomplete_candidates(&world, "setowner 6 e"),
        vec!["setowner 6 EJP"]
    );
    assert_eq!(
        autocomplete_candidates(&world, "set_owner 6 e"),
        vec!["set_owner 6 EJP"]
    );

    // プロヴィンス ID(1..=47)。
    let provinces = autocomplete_candidates(&world, "setcontroller ");
    assert_eq!(provinces.len(), 47);
    assert_eq!(provinces.first().unwrap(), "setcontroller 1");
    assert_eq!(provinces.last().unwrap(), "setcontroller 47");
    assert!(provinces.contains(&"setcontroller 34".to_string()));

    let by_prefix = autocomplete_candidates(&world, "set_controller 3");
    assert_eq!(by_prefix.len(), 11); // 3, 30..=39
    assert!(by_prefix.contains(&"set_controller 34".to_string()));

    // info のプロヴィンス ID。
    let info = autocomplete_candidates(&world, "info ");
    assert_eq!(info.len(), 47);
    assert_eq!(info.first().unwrap(), "info 1");
    assert_eq!(info.last().unwrap(), "info 47");
    assert_eq!(
        autocomplete_candidates(&world, "info 34"),
        vec!["info 34"]
    );
    assert_eq!(autocomplete_candidates(&world, "info 4").len(), 9); // 4, 40..=47

    // annex の国タグ。
    assert_eq!(
        autocomplete_candidates(&world, "annex "),
        vec!["annex EJP", "annex KYU", "annex WJP"]
    );
    assert_eq!(autocomplete_candidates(&world, "annex W"), vec!["annex WJP"]);
    assert_eq!(
        autocomplete_candidates(&world, "annex WJP "),
        vec!["annex WJP EJP", "annex WJP KYU", "annex WJP WJP"]
    );

    // 未知コマンド・過剰な引数位置は候補なし。
    assert!(autocomplete_candidates(&world, "foo ").is_empty());
    assert!(autocomplete_candidates(&world, "mapmode ").is_empty());
}

#[test]
fn help_text_lists_core_commands_and_examples() {
    let help = help_text();
    for command in ["info", "setowner", "setcontroller", "annex", "adj", "path"] {
        assert!(help.contains(command), "help に {command} がありません");
    }
    for example in ["setowner 6 EJP", "setcontroller 34 EJP", "annex WJP EJP", "path 1 47"] {
        assert!(help.contains(example), "help に例 {example} がありません");
    }
    assert!(help.contains("set_owner") && help.contains("set_controller"));
    // 表示・再生制御は gsg-app のヘルプ側。
    assert!(!help.contains("mapmode") && !help.contains("reload"));
}

// ---------------------------------------------------------------------------
// 5. Milestone 2: 時間進行・隣接グラフ・A* 経路探索の結合検証
// ---------------------------------------------------------------------------

fn path_ids(result: &PathResult) -> Vec<u16> {
    result.provinces.iter().map(|p| p.0).collect()
}

/// `path ... same_owner` 相当の通行条件 (始点の controller と同じ陸地県のみ通れる)。
fn same_controller(world: &World, start: ProvinceId) -> impl Fn(ProvinceId) -> bool + '_ {
    let start_controller = world.provinces[start.0 as usize].controller;
    move |p: ProvinceId| {
        world.province(p).is_some_and(|province| {
            province.kind == ProvinceKind::Land
                && start_controller.is_some()
                && province.controller == start_controller
        })
    }
}

fn edge_kind(world: &World, from: u16, to: u16) -> Option<EdgeKind> {
    world
        .adjacency()
        .neighbors(ProvinceId(from))
        .iter()
        .find(|e| e.to.0 == to)
        .map(|e| e.kind)
}

fn path_cost(graph: &AdjacencyGraph, result: &PathResult) -> u32 {
    result
        .provinces
        .windows(2)
        .map(|w| {
            graph
                .neighbors(w[0])
                .iter()
                .find(|e| e.to == w[1])
                .unwrap_or_else(|| panic!("エッジ {} -> {} がありません", w[0], w[1]))
                .cost
        })
        .sum()
}

/// A* の最適性を照合するための独立 Dijkstra (`h = 0`)。
fn dijkstra_cost(graph: &AdjacencyGraph, start: ProvinceId, goal: ProvinceId) -> Option<u32> {
    let mut dist = vec![u32::MAX; graph.num_provinces()];
    let mut heap = BinaryHeap::new();
    dist[usize::from(start.0)] = 0;
    heap.push(Reverse((0u32, start.0)));
    while let Some(Reverse((cost, id))) = heap.pop() {
        if cost > dist[usize::from(id)] {
            continue;
        }
        if id == goal.0 {
            return Some(cost);
        }
        for edge in graph.neighbors(ProvinceId(id)) {
            let next = cost.saturating_add(edge.cost);
            let slot = usize::from(edge.to.0);
            if next < dist[slot] {
                dist[slot] = next;
                heap.push(Reverse((next, edge.to.0)));
            }
        }
    }
    None
}

#[test]
fn real_clock_advance_hits_day_and_month_boundary_events() {
    let mut world = load_real();
    assert_eq!(world.clock().tick, 0);
    assert_eq!(world.clock().format_datetime(), "1936-01-01 00:00");

    // 1/31 23:00 (= 30 日 + 23 時間) まで進める。
    let first_events = world.step_n(743).unwrap();
    assert_eq!(world.clock().tick, 743);
    assert_eq!(world.clock().format_datetime(), "1936-01-31 23:00");
    // 1/2..=1/31 の 30 日分の DayChanged と最後の TickAdvanced のみ (月跨ぎなし)。
    assert_eq!(first_events.len(), 31);
    assert_eq!(
        first_events
            .iter()
            .filter(|e| matches!(e, WorldEvent::DayChanged { .. }))
            .count(),
        30
    );
    assert!(!first_events
        .iter()
        .any(|e| matches!(e, WorldEvent::MonthChanged { .. })));
    assert_eq!(
        first_events.first(),
        Some(&WorldEvent::DayChanged {
            year: 1936,
            month: 1,
            day: 2
        })
    );
    assert_eq!(
        first_events.last(),
        Some(&WorldEvent::TickAdvanced { tick: 743 })
    );

    world.id_texture_dirty = false;
    world.lookup_dirty = false;

    // 23:00 -> 24:00 で日付と月が同時に替わる。
    let second = world.step();
    assert_eq!(
        second,
        vec![
            WorldEvent::DayChanged {
                year: 1936,
                month: 2,
                day: 1
            },
            WorldEvent::MonthChanged {
                year: 1936,
                month: 2
            },
            WorldEvent::TickAdvanced { tick: 744 },
        ]
    );
    assert_eq!(world.clock().format_datetime(), "1936-02-01 00:00");
    assert_eq!(world.clock().total_days(), 31);
    // 時間進行はマップ描画の再転送フラグを立てない。
    assert!(!world.id_texture_dirty && !world.lookup_dirty);

    // 上限超過は拒否され、時計は進まない。
    assert!(matches!(
        world.step_n(MAX_ADVANCE_TICKS + 1),
        Err(CommandError::TickCountTooLarge { .. })
    ));
    assert_eq!(world.clock().tick, 744);
}

#[test]
fn japan_straits_link_hokkaido_to_okinawa_through_seam_pairs() {
    let world = load_real();
    // コンソールの `path` パースから経路探索までの結合。
    assert_eq!(
        parse_console_line(&world, "path 1 47").unwrap(),
        ConsoleAction::Query(Query::Path {
            from: ProvinceId(1),
            to: ProvinceId(47),
            same_owner: false
        })
    );

    let mut pathfinder = Pathfinder::new();
    let result = pathfinder
        .find_path(world.adjacency(), ProvinceId(1), ProvinceId(47), |_| true)
        .expect("北海道 -> 沖縄 は海峡経由で到達できる");
    assert_eq!(result.provinces.first(), Some(&ProvinceId(1)));
    assert_eq!(result.provinces.last(), Some(&ProvinceId(47)));
    assert!(result.provinces.len() > 2);
    assert!(!result.provinces.contains(&ProvinceId(0)));

    // 北海道-青森と鹿児島-沖縄の海峡ペアが経路に含まれる。
    for (from, to) in [(1u16, 2u16), (46, 47)] {
        assert!(
            result
                .provinces
                .windows(2)
                .any(|w| w[0] == ProvinceId(from) && w[1] == ProvinceId(to)),
            "{from} -> {to} が経路に含まれません: {:?}",
            path_ids(&result)
        );
        assert_eq!(edge_kind(&world, from, to), Some(EdgeKind::Strait));
    }

    // 経路の各エッジコスト合計は A* の総コストと一致する。
    assert_eq!(path_cost(world.adjacency(), &result), result.total_cost);
    assert_eq!(
        Some(result.total_cost),
        dijkstra_cost(world.adjacency(), ProvinceId(1), ProvinceId(47))
    );
}

#[test]
fn unreachable_without_adjacencies_but_honshu_stays_connected() {
    let temp = TempAssets::new();
    let adjacencies = temp.path().join("data/adjacencies.json");
    assert!(adjacencies.exists());
    fs::remove_file(&adjacencies).unwrap();

    let world = World::load_from_dir(temp.path()).unwrap();
    assert_eq!(world.provinces.len(), 48);
    assert_eq!(world.adjacency().centroids.len(), world.provinces.len());
    // 陸路のみ: 北海道 (1) と沖縄 (47) は島で孤立する。
    assert!(world.adjacency().neighbors(ProvinceId(1)).is_empty());
    assert!(world.adjacency().neighbors(ProvinceId(47)).is_empty());

    let mut pathfinder = Pathfinder::new();
    assert!(pathfinder
        .find_path(world.adjacency(), ProvinceId(1), ProvinceId(47), |_| true)
        .is_none());
    assert!(pathfinder
        .find_path(world.adjacency(), ProvinceId(1), ProvinceId(13), |_| true)
        .is_none());

    // 本州内 (東京 -> 大阪) は海峡なしでも到達できる。
    let honshu = pathfinder
        .find_path(world.adjacency(), ProvinceId(13), ProvinceId(27), |_| true)
        .expect("本州内は陸路で到達できる");
    assert_eq!(honshu.provinces.first(), Some(&ProvinceId(13)));
    assert_eq!(honshu.provinces.last(), Some(&ProvinceId(27)));
    assert!(
        honshu.provinces.iter().all(|p| (2..=35).contains(&p.0)),
        "本州外の県を通っています: {:?}",
        path_ids(&honshu)
    );
    assert!(honshu.total_cost > 0);
}

#[test]
fn unknown_adjacency_id_reload_rolls_back_clock_and_graph() {
    let temp = TempAssets::new();
    let mut world = World::load_from_dir(temp.path()).unwrap();
    let wjp = cid(&world, "WJP");

    world.step_n(100).unwrap();
    run(&mut world, "setcontroller 34 EJP");
    assert_eq!(world.clock().tick, 100);

    let before_debug = format!("{world:?}");
    let before_clock = *world.clock();
    let before_adjacency = world.adjacency().clone();
    let before_controllers: Vec<Option<RealmId>> =
        world.provinces.iter().map(|p| p.controller).collect();
    let adjacencies = temp.path().join("data/adjacencies.json");

    for bad in [
        r#"[{"from":1,"to":48,"kind":"strait"}]"#, // provinces.len() == 48 は範囲外
        r#"[{"from":0,"to":2,"kind":"strait"}]"#,  // 0 は海域
    ] {
        fs::write(&adjacencies, bad).unwrap();
        assert!(
            matches!(
                world.reload_from_dir(temp.path()),
                Err(LoadError::UnknownAdjacencyProvince { .. })
            ),
            "{bad}"
        );
        assert_eq!(format!("{world:?}"), before_debug, "{bad}");
        assert_eq!(*world.clock(), before_clock);
        assert_eq!(world.adjacency(), &before_adjacency);
        assert_eq!(
            world
                .provinces
                .iter()
                .map(|p| p.controller)
                .collect::<Vec<_>>(),
            before_controllers,
            "ロールバック後も占領状態は維持される"
        );
    }

    // 正常なファイルならグラフだけが差し替わり、clock は引き継がれる。
    fs::write(&adjacencies, r#"[{"from":1,"to":3,"kind":"canal"}]"#).unwrap();
    assert_eq!(
        world.reload_from_dir(temp.path()).unwrap(),
        vec![WorldEvent::WorldReloaded]
    );
    assert_eq!(*world.clock(), before_clock);
    assert_ne!(world.adjacency(), &before_adjacency);
    assert_eq!(edge_kind(&world, 1, 3), Some(EdgeKind::Canal));
    assert_eq!(world.provinces[34].controller, Some(wjp), "リロードで占領は破棄");
}

#[test]
fn same_owner_route_reroutes_then_breaks_after_setcontroller() {
    let mut world = load_real();
    let ejp = cid(&world, "EJP");
    let kyu = cid(&world, "KYU");
    let mut pathfinder = Pathfinder::new();

    assert_eq!(world.provinces[1].controller, Some(ejp));
    let base = pathfinder
        .find_path(
            world.adjacency(),
            ProvinceId(1),
            ProvinceId(13),
            same_controller(&world, ProvinceId(1)),
        )
        .expect("同一 controller の経路");
    assert_eq!(path_ids(&base), vec![1, 2, 5, 6, 7, 8, 12, 13]);
    // 九州所有の大阪 (27) は same_owner では入れない。
    assert!(pathfinder
        .find_path(
            world.adjacency(),
            ProvinceId(1),
            ProvinceId(27),
            same_controller(&world, ProvinceId(1)),
        )
        .is_none());

    // 経路途中の秋田 (5) を九州が占領 -> 同一 controller の県だけを辿ると迂回する。
    world
        .apply_command(
            SimCommand::SetController {
                province: ProvinceId(5),
                realm: kyu,
            },
        )
        .unwrap();
    let detour = pathfinder
        .find_path(
            world.adjacency(),
            ProvinceId(1),
            ProvinceId(13),
            same_controller(&world, ProvinceId(1)),
        )
        .expect("秋田を避ける迂回路");
    assert_ne!(detour, base, "経路が変わっていません");
    assert!(!detour.provinces.contains(&ProvinceId(5)));
    assert!(detour.total_cost > base.total_cost);
    assert!(detour
        .provinces
        .iter()
        .all(|p| world.provinces[p.0 as usize].controller == Some(ejp)));
    // フィルタなしなら幾何的に最短の元の経路のまま。
    assert_eq!(
        pathfinder
            .find_path(world.adjacency(), ProvinceId(1), ProvinceId(13), |_| {
                true
            })
            .unwrap(),
        base
    );

    // 北海道の唯一の出入口である青森 (2) を占領されると同一 controller では到達不可。
    world
        .apply_command(
            SimCommand::SetController {
                province: ProvinceId(2),
                realm: kyu,
            },
        )
        .unwrap();
    assert!(pathfinder
        .find_path(
            world.adjacency(),
            ProvinceId(1),
            ProvinceId(13),
            same_controller(&world, ProvinceId(1)),
        )
        .is_none());
    assert!(pathfinder
        .find_path(world.adjacency(), ProvinceId(1), ProvinceId(13), |_| true)
        .is_some());
}

#[test]
fn reused_pathfinder_matches_fresh_searches_on_real_map() {
    let world = load_real();
    let mut reused = Pathfinder::new();
    let mut rng = 0x1234_5678u32;
    let mut found = 0;
    let mut unreachable = 0;

    for i in 0..120 {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let start = ((rng >> 8) % 47) as u16 + 1;
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let goal = ((rng >> 8) % 47) as u16 + 1;
        let same_owner = i % 3 == 0;
        let start_controller = world.provinces[start as usize].controller;
        let filter = |p: ProvinceId| {
            !same_owner
                || world
                    .province(p)
                    .is_some_and(|province| province.controller == start_controller)
        };

        let reused_result =
            reused.find_path(world.adjacency(), ProvinceId(start), ProvinceId(goal), filter);
        let fresh_result = Pathfinder::new().find_path(
            world.adjacency(),
            ProvinceId(start),
            ProvinceId(goal),
            filter,
        );
        assert_eq!(
            reused_result, fresh_result,
            "{i}: {start} -> {goal} (same_owner={same_owner})"
        );
        if reused_result.is_some() {
            found += 1;
        } else {
            unreachable += 1;
        }
    }

    assert!(found >= 80, "到達可能ケースが少なすぎます: {found}");
    assert!(unreachable >= 1, "到達不可ケースがありません");
}

#[test]
fn synthetic_10k_grid_csr_and_corner_to_corner_astar_matches_dijkstra() {
    let (width, height) = (100u32, 100u32);
    let count = 10_000usize;
    let grid: Vec<u16> = (1..=10_000u16).collect();

    let build_start = std::time::Instant::now();
    let graph = AdjacencyGraph::build(count + 1, width, height, false, false, &grid, &[]).unwrap();
    let build_time = build_start.elapsed();
    assert_eq!(graph.num_provinces(), count + 1);
    assert_eq!(graph.offsets.len(), count + 2);
    // 水平 99*100 本 + 垂直 99*100 本を双方向に展開した数。
    assert_eq!(graph.edges.len(), 39_600);
    assert_eq!(graph.neighbors(ProvinceId(1)).len(), 2); // 左上角
    assert_eq!(graph.neighbors(ProvinceId(10_000)).len(), 2); // 右下角
    assert_eq!(graph.neighbors(ProvinceId(5_050)).len(), 4); // 内部

    let mut pathfinder = Pathfinder::with_capacity(count + 1);
    let search_start = std::time::Instant::now();
    let result = pathfinder
        .find_path(&graph, ProvinceId(1), ProvinceId(10_000), |_| true)
        .expect("角から角への経路");
    let search_time = search_start.elapsed();

    assert_eq!(result.provinces.len(), 199); // マンハッタン 198 ホップ + 始点
    assert_eq!(result.provinces.first(), Some(&ProvinceId(1)));
    assert_eq!(result.provinces.last(), Some(&ProvinceId(10_000)));
    assert_eq!(
        Some(result.total_cost),
        dijkstra_cost(&graph, ProvinceId(1), ProvinceId(10_000))
    );
    assert_eq!(path_cost(&graph, &result), result.total_cost);

    // 各辺は名目 DIST_SCALE / 100 = 100 コスト (f32 重心の丸めで 101 になりうる)。
    let mut costs: Vec<u32> = graph.edges.iter().map(|e| e.cost).collect();
    costs.sort_unstable();
    costs.dedup();
    assert!(
        costs.iter().all(|c| (100..=101).contains(c)),
        "均一グリッドのエッジコストが想定外です: {costs:?}"
    );
    // 最短ホップ数 198 を保ったまま、全エッジ同一コスト相当の総コストになる。
    assert!((198 * 100..=198 * 101).contains(&result.total_cost));

    assert!(build_time.as_secs() < 5, "CSR 構築に {build_time:?}");
    assert!(search_time.as_secs() < 5, "A* に {search_time:?}");
}

#[test]
fn wrap_x_synthetic_map_routes_through_the_seam() {
    let (width, height) = (20u32, 4u32);
    let grid: Vec<u16> = (1..=80u16).collect();
    let graph = AdjacencyGraph::build(81, width, height, true, false, &grid, &[]).unwrap();
    assert!(graph.wrap_x && !graph.wrap_y);

    // 左端 x=0 (id 1) と右端 x=19 (id 20) が継ぎ目で隣接する。
    let seam = graph
        .neighbors(ProvinceId(1))
        .iter()
        .find(|e| e.to == ProvinceId(20))
        .expect("継ぎ目の隣接エッジ");
    assert_eq!(seam.kind, EdgeKind::Land);
    // 重心距離も継ぎ目越しの最短側 (0.05 ≒ 1/20) である。
    assert!((graph.centroid_uv_distance(ProvinceId(1), ProvinceId(20)) - 0.05).abs() < 0.02);

    let mut pathfinder = Pathfinder::new();
    let direct = pathfinder
        .find_path(&graph, ProvinceId(1), ProvinceId(20), |_| true)
        .unwrap();
    assert_eq!(path_ids(&direct), vec![1, 20]);
    assert_eq!(direct.total_cost, seam.cost);

    // x=1 から x=19 へは継ぎ目経由 (2 ホップ) が内陸 (18 ホップ) より短い。
    let across = pathfinder
        .find_path(&graph, ProvinceId(2), ProvinceId(20), |_| true)
        .unwrap();
    assert_eq!(path_ids(&across), vec![2, 1, 20]);

    let mirrored = pathfinder
        .find_path(&graph, ProvinceId(1), ProvinceId(19), |_| true)
        .unwrap();
    assert_eq!(path_ids(&mirrored), vec![1, 20, 19]);
    assert!(mirrored.total_cost < 18 * seam.cost);
}

// ---------------------------------------------------------------------------
// 6. Milestone 2.5 Step 2: Realm ツリー
// ---------------------------------------------------------------------------

#[test]
fn real_assets_load_from_realms_json_without_parents_or_warnings() {
    assert!(assets_dir().join("data/realms.json").is_file());
    assert!(
        !assets_dir().join("data/countries.json").exists(),
        "日本地図アセットは realms.json へ移行済み"
    );
    let (world, warnings) = gsg_core::load_from_dir_with_warnings(assets_dir()).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(world.realms.len(), 4);
    assert!(world.realms.iter().all(|r| r.parent.is_none()));
    for r in world.realms.iter().skip(1) {
        assert_eq!(world.top_realm(r.id), r.id);
    }
}

#[test]
fn legacy_countries_json_assets_still_load_and_match_realms_json() {
    let temp = TempAssets::new();
    fs::rename(
        temp.path().join("data/realms.json"),
        temp.path().join("data/countries.json"),
    )
    .unwrap();
    let (legacy, warnings) = gsg_core::load_from_dir_with_warnings(temp.path()).unwrap();
    assert_eq!(warnings.len(), 1, "非推奨警告: {warnings:?}");
    let current = load_real();
    assert_eq!(legacy.realms, current.realms);
    assert_eq!(legacy.states, current.states);
    assert_eq!(legacy.provinces, current.provinces);
    assert_eq!(legacy.id_grid, current.id_grid);
}

#[test]
fn setparent_makes_puppet_territory_suzerain_colored_and_rejects_cycles_on_real_map() {
    let mut world = load_real();
    let (ejp, wjp, kyu) = (cid(&world, "EJP"), cid(&world, "WJP"), cid(&world, "KYU"));
    let color = |w: &World, id: RealmId| w.realms[id.0 as usize].color;

    // 傀儡化前: 九州 (県 40..=47) は九州沖縄連合の色。
    let lut = world.build_primary_lut(MapMode::Country);
    assert_eq!(&px(&lut, 43)[..3], &color(&world, kyu));

    world.lookup_dirty = false;
    let r = run(&mut world, "setparent KYU WJP");
    assert!(world.lookup_dirty);
    assert_eq!(
        r.events,
        vec![WorldEvent::RealmParentChanged {
            realm: kyu,
            old_parent: None,
            new_parent: Some(wjp),
        }]
    );
    assert_eq!(world.top_realm(kyu), wjp);
    assert!(world.same_top_realm(kyu, wjp));
    assert!(!world.same_top_realm(kyu, ejp));
    // 直接の所有者はそのまま KYU。国家モードの色だけが宗主 WJP の色になる。
    assert_eq!(world.province_owner(ProvinceId(43)), kyu);
    let lut = world.build_primary_lut(MapMode::Country);
    for id in 40..=47u16 {
        assert_eq!(&px(&lut, id)[..3], &color(&world, wjp), "県 {id}");
        assert_eq!(px(&lut, id)[3], 0);
    }
    // ステート / プロヴィンスモードは階層の影響を受けない。
    assert_eq!(
        &px(&world.build_primary_lut(MapMode::State), 43)[..3],
        &world.states[8].color
    );
    assert_eq!(
        &px(&world.build_primary_lut(MapMode::Province), 43)[..3],
        &world.provinces[43].rgb
    );

    // 宗主 WJP が傀儡 KYU の県を駐留 → 占領斜線なし。EJP が駐留 → 斜線あり。
    run(&mut world, "setcontroller 43 WJP");
    assert_eq!(px(&world.build_primary_lut(MapMode::Country), 43)[3], 0);
    let hier = world.build_hierarchy_lut();
    assert_eq!(hier[43 * 4 + 3] & HIERARCHY_FLAG_OCCUPIED, 0);
    run(&mut world, "setcontroller 43 EJP");
    let lut = world.build_primary_lut(MapMode::Country);
    assert_eq!(px(&lut, 43)[3], 255);
    assert_eq!(&px(&world.build_secondary_lut(), 43)[..3], &color(&world, ejp));
    let hier = world.build_hierarchy_lut();
    assert_eq!(hier[43 * 4 + 1], wjp.0, "owner 列は最上位 Realm");
    assert_eq!(hier[43 * 4 + 2], ejp.0);
    assert_eq!(hier[43 * 4 + 3] & HIERARCHY_FLAG_OCCUPIED, HIERARCHY_FLAG_OCCUPIED);

    // 循環・自己参照は拒否され、World は変化しない。
    let before = format!("{world:?}");
    for line in ["setparent WJP KYU", "setparent KYU KYU"] {
        let action = parse_console_line(&world, line).unwrap();
        let ConsoleAction::Sim(cmd) = action else {
            panic!("{line}")
        };
        let err = world.apply_command(cmd).unwrap_err();
        assert!(
            matches!(err, CommandError::ParentCycle { .. } | CommandError::SelfParent(_)),
            "{line}: {err}"
        );
    }
    assert_eq!(format!("{world:?}"), before);

    // 独立に戻す。
    run(&mut world, "setparent KYU none");
    assert_eq!(world.top_realm(kyu), kyu);
    let lut = world.build_primary_lut(MapMode::Country);
    assert_eq!(&px(&lut, 47)[..3], &color(&world, kyu));
}

#[test]
fn same_owner_path_filter_stays_direct_controller_equality_even_for_puppets() {
    let mut world = load_real();
    run(&mut world, "setparent KYU WJP");
    // 近畿 (WJP) の大阪 27 と、九州 (KYU) の福岡 40 は同じ最上位だが、直接の controller は別。
    let (wjp, kyu) = (cid(&world, "WJP"), cid(&world, "KYU"));
    assert!(world.same_top_realm(
        world.provinces[27].controller.unwrap(),
        world.provinces[40].controller.unwrap()
    ));
    let same = same_controller(&world, ProvinceId(27));
    assert!(same(ProvinceId(27)));
    assert!(!same(ProvinceId(40)), "same_owner は直接一致のまま (same_top_realm にしない)");
    assert_eq!(world.provinces[27].controller, Some(wjp));
    assert_eq!(world.provinces[40].controller, Some(kyu));
}

/// `local_maps/hoi4_mod` (git 管理外・countries.json 形式) が互換読み込みでロードできること。
/// ディレクトリが無い環境 (CI / クローン直後) ではスキップする。
#[test]
fn local_hoi4_mod_map_loads_through_legacy_countries_json() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local_maps/hoi4_mod");
    if !dir.join("data").is_dir() {
        eprintln!("skip: {} が無い", dir.display());
        return;
    }
    let (world, warnings) = gsg_core::load_from_dir_with_warnings(&dir).expect("hoi4_mod を読み込めること");
    if dir.join("data/realms.json").exists() {
        // HoI4 の adjacencies.csv には画素上で接していない impassable 指定が含まれ、
        // それらは blocked の非隣接警告になる。それ以外の警告は出ないこと。
        assert!(
            warnings.iter().all(|w| w.contains("blocked pair is not pixel-adjacent")),
            "{warnings:?}"
        );
    } else {
        assert!(warnings.iter().any(|w| w.contains("countries.json")), "{warnings:?}");
    }
    assert!(world.realms.len() > 100, "HoI4 の国数: {}", world.realms.len());
    assert!(world.realms.iter().all(|r| r.parent.is_none()), "旧形式は常に独立");
    assert!(world.provinces.len() > 1000);
    assert_eq!(
        world.id_grid.len(),
        world.map_width as usize * world.map_height as usize
    );
    // 傀儡化も旧形式データの上でそのまま動く。
    let mut world = world;
    let a = RealmId(1);
    let b = RealmId(2);
    world
        .apply_command(SimCommand::SetParent {
            realm: b,
            parent: Some(a),
        })
        .unwrap();
    assert_eq!(world.top_realm(b), a);
}

// ---------------------------------------------------------------------------
// 7. Milestone 2.5 Step 3: ProvinceKind (海・湖・通行不可)
// ---------------------------------------------------------------------------

/// 始点から全頂点への最短コスト (Dijkstra、到達不可は `u32::MAX`)。
fn dijkstra_all(graph: &AdjacencyGraph, start: ProvinceId) -> Vec<u32> {
    let mut dist = vec![u32::MAX; graph.num_provinces()];
    let mut heap = BinaryHeap::new();
    dist[usize::from(start.0)] = 0;
    heap.push(Reverse((0u32, start.0)));
    while let Some(Reverse((cost, id))) = heap.pop() {
        if cost > dist[usize::from(id)] {
            continue;
        }
        for edge in graph.neighbors(ProvinceId(id)) {
            let next = cost.saturating_add(edge.cost);
            let slot = usize::from(edge.to.0);
            if next < dist[slot] {
                dist[slot] = next;
                heap.push(Reverse((next, edge.to.0)));
            }
        }
    }
    dist
}

#[test]
fn japan_heuristic_is_admissible_and_consistent_for_all_province_pairs() {
    let world = load_real();
    let graph = world.adjacency();
    let n = graph.num_provinces() as u16;
    let mut pathfinder = Pathfinder::new();
    let mut tight = 0usize;
    for goal in 1..n {
        let goal = ProvinceId(goal);
        // 一貫性: 全エッジで h(u) <= cost(u, v) + h(v)、h(goal) = 0。
        assert_eq!(graph.heuristic(goal, goal), 0);
        for u in 1..n {
            let hu = graph.heuristic(ProvinceId(u), goal);
            for e in graph.neighbors(ProvinceId(u)) {
                assert!(
                    hu <= e.cost + graph.heuristic(e.to, goal),
                    "inconsistent: u={u} v={} goal={}",
                    e.to.0,
                    goal.0
                );
            }
        }
    }
    for start in 1..n {
        let dist = dijkstra_all(graph, ProvinceId(start));
        for goal in 1..n {
            let h = graph.heuristic(ProvinceId(start), ProvinceId(goal));
            // 許容性: 実際の最短コストを超えない。
            assert!(
                h <= dist[usize::from(goal)],
                "h({start},{goal}) = {h} > shortest {}",
                dist[usize::from(goal)]
            );
            if h * 10 >= dist[usize::from(goal)] * 9 {
                tight += 1;
            }
            // A* の総コストは Dijkstra と一致する (最適性)。
            let r = pathfinder
                .find_path(graph, ProvinceId(start), ProvinceId(goal), |_| true)
                .unwrap();
            assert_eq!(r.total_cost, dist[usize::from(goal)], "{start} -> {goal}");
        }
    }
    // 緩すぎるヒューリスティック (常に 0 など) になっていない: 多くの組で最短コストの 9 割以上。
    assert!(tight > 100, "heuristic is too weak: tight pairs = {tight}");
}

#[test]
fn japan_path_1_to_47_matches_m2_exact_route_and_cost() {
    let world = load_real();
    let mut pathfinder = Pathfinder::new();
    let result = pathfinder
        .find_path(world.adjacency(), ProvinceId(1), ProvinceId(47), |p| {
            world
                .province(p)
                .is_some_and(|q| q.kind == ProvinceKind::Land)
        })
        .expect("北海道 -> 沖縄");
    assert_eq!(
        path_ids(&result),
        vec![1, 2, 5, 6, 15, 16, 17, 18, 26, 28, 33, 34, 35, 40, 43, 46, 47]
    );
    assert_eq!(result.total_cost, 12371);
}

#[test]
fn synthetic_sea_lake_impassable_keeps_sea_edges_but_land_pathfinder_uses_strait() {
    let temp = TempAssets::new();
    let dir = temp.path();
    fs::write(
        dir.join("data/realms.json"),
        r#"[{"tag":"AAA","name":"Alpha","color":[200,0,0]}]"#,
    )
    .unwrap();
    fs::write(
        dir.join("data/states.json"),
        r#"[{"id":1,"name":"S1","owner":"AAA","color":[10,10,10]}]"#,
    )
    .unwrap();
    // 5x1: [P1(Land), P3(Sea), P2(Land), P4(Lake), P5(Impassable)]
    fs::write(
        dir.join("data/provinces.json"),
        r#"{"sea_rgb":[0,0,255],"provinces":[
            {"id":1,"name":"L1","rgb":[1,1,1],"state_id":1},
            {"id":2,"name":"L2","rgb":[2,2,2],"state_id":1},
            {"id":3,"name":"Sea","rgb":[3,3,3],"kind":"sea"},
            {"id":4,"name":"Lake","rgb":[4,4,4],"kind":"lake"},
            {"id":5,"name":"Peak","rgb":[5,5,5],"kind":"impassable"}]}"#,
    )
    .unwrap();
    let mut img = image::RgbImage::new(5, 1);
    for (x, rgb) in [
        [1, 1, 1],
        [3, 3, 3],
        [2, 2, 2],
        [4, 4, 4],
        [5, 5, 5],
    ]
    .into_iter()
    .enumerate()
    {
        img.put_pixel(x as u32, 0, image::Rgb(rgb));
    }
    img.save(dir.join("map/japan_provinces.png")).unwrap();
    let _ = fs::remove_file(dir.join("data/adjacencies.json"));
    let _ = fs::remove_file(dir.join("data/units.json"));

    let world = World::load_from_dir(dir).unwrap();
    // 隣接グラフ自体には海 (P3) も含まれる (P1 - P3 - P2)。
    let n1: Vec<u16> = world
        .adjacency()
        .neighbors(ProvinceId(1))
        .iter()
        .map(|e| e.to.0)
        .collect();
    assert_eq!(n1, vec![3]);

    // 陸の経路探索は Land のみ通行可なので、海 (P3) を通って P1 -> P2 へは行けない。
    let mut pf = Pathfinder::new();
    let is_land = |p: ProvinceId| {
        world
            .province(p)
            .is_some_and(|q| q.kind == ProvinceKind::Land)
    };
    assert!(pf.find_path(world.adjacency(), ProvinceId(1), ProvinceId(2), is_land).is_none());
    assert!(pf.find_path(world.adjacency(), ProvinceId(1), ProvinceId(3), is_land).is_none());
    assert!(pf.find_path(world.adjacency(), ProvinceId(2), ProvinceId(5), is_land).is_none());

    // 海峡定義 (P1 <-> P2) を追加すると海峡経由で到達できる。
    fs::write(
        dir.join("data/adjacencies.json"),
        r#"[{"from":1,"to":2,"kind":"strait"}]"#,
    )
    .unwrap();
    let world = World::load_from_dir(dir).unwrap();
    let res = pf
        .find_path(world.adjacency(), ProvinceId(1), ProvinceId(2), |p| {
            world
                .province(p)
                .is_some_and(|q| q.kind == ProvinceKind::Land)
        })
        .expect("海峡経由で到達できること");
    assert_eq!(path_ids(&res), vec![1, 2]);
}

#[test]
fn local_hoi4_mod_reconverted_with_sea_and_lake_loads_and_builds_luts() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local_maps/hoi4_mod");
    if !dir.join("data/realms.json").is_file() {
        eprintln!("skip: {} が無い (または未再変換)", dir.display());
        return;
    }
    let (world, warnings) = gsg_core::load_from_dir_with_warnings(&dir).expect("再変換済み hoi4_mod をロードできること");
    assert!(
        warnings.iter().all(|w| w.contains("blocked")),
        "予期しない警告: {warnings:?}"
    );
    let land = world.provinces.iter().filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land).count();
    let sea = world.provinces.iter().filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Sea).count();
    let lake = world.provinces.iter().filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Lake).count();
    let impassable = world.provinces.iter().filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Impassable).count();
    assert_eq!(land + impassable, 10_197);
    assert_eq!(sea, 3_133);
    assert_eq!(lake, 129);
    assert_eq!(world.realms.len() - 1, 100);
    assert_eq!(world.states.len() - 1, 1075);

    let lut = world.build_lookup(MapMode::Country);
    let first_sea = world.provinces.iter().find(|p| p.id.0 != 0 && p.kind == ProvinceKind::Sea).unwrap();
    let first_lake = world.provinces.iter().find(|p| p.id.0 != 0 && p.kind == ProvinceKind::Lake).unwrap();
    assert_eq!(lut.flags[first_sea.id.0 as usize], PROVINCE_FLAG_SEA);
    assert_eq!(lut.flags[first_lake.id.0 as usize], PROVINCE_FLAG_SEA | PROVINCE_FLAG_LAKE);
    if let Some(first_imp) = world.provinces.iter().find(|p| p.id.0 != 0 && p.kind == ProvinceKind::Impassable) {
        assert_eq!(lut.flags[first_imp.id.0 as usize], gsg_core::PROVINCE_FLAG_IMPASSABLE);
    }
    assert_eq!(
        lut.hierarchy[first_sea.id.0 as usize * 4 + 3] & HIERARCHY_FLAG_SEA,
        HIERARCHY_FLAG_SEA
    );
    assert_eq!(
        lut.hierarchy[first_lake.id.0 as usize * 4 + 3] & HIERARCHY_FLAG_SEA,
        HIERARCHY_FLAG_SEA
    );
}

// ---------------------------------------------------------------------------
// Milestone 3a Step 2: data_hash 互換・state_hash・リプレイ
// ---------------------------------------------------------------------------

/// M4a Step 3: 新しい資源・勝敗のルールを指定していない `assets/` では、資源の仕組みも勝敗判定も無効
/// (資源は 0 のまま、`RecruitUnit` は拒否、決着しない)。`data_hash` は下のテストで固定している。
#[test]
fn assets_without_m4a_rules_keep_resources_and_victory_disabled() {
    let mut world = load_real();
    assert!(!world.resources_enabled());
    assert!(!world.scenario().rules.victory_enabled());
    assert_eq!(world.scenario().labels.resource, gsg_core::DEFAULT_RESOURCE_LABEL);
    world.step_n(24 * 30).unwrap();
    assert!(world.match_outcome().is_none());
    for realm in &world.realms {
        assert_eq!(world.stockpile(realm.id), gsg_core::Fixed::ZERO);
    }
    let unit = world.units()[0].clone();
    assert!(matches!(
        world.apply_command(SimCommand::RecruitUnit { owner: unit.owner, province: unit.location, unit_type: None }),
        Err(gsg_core::CommandError::RecruitDisabled)
    ));
}

/// `seed` 追加 (M3a) の前後で既存アセットの `data_hash` が変わらないこと。
/// 値は M3a 着手前 (`d0916bd`) のコードで `assets/` を読んで得たもの。
///
/// M3b で `assets/data/units.json` (初期ユニット) を足したので、実アセットの値は変わった。
/// `units.json` と `rules` を持たないアセットでは M3a 以前と同じ値になることを、
/// 一時コピーから `units.json` を消して確かめる。
#[test]
fn assets_data_hash_is_unchanged_by_seed_support() {
    let with_units = load_real();
    assert!(with_units.initial_units.is_some());
    assert_eq!(gsg_core::format_hash(with_units.data_hash()), "0x412409b7a4d549b9");

    let base = TempAssets::new();
    fs::remove_file(base.path().join("data/units.json")).unwrap();
    let world = World::load_from_dir(base.path()).unwrap();
    assert!(world.initial_units.is_none() && world.units().is_empty());
    assert_eq!(world.scenario().seed, 0);
    assert_eq!(world.scenario().rules, gsg_core::Rules::default());
    assert_eq!(gsg_core::format_hash(world.data_hash()), "0x4e7d9a76b6f04eea");

    // scenario.json に seed を足しても data_hash は同じ (PRNG 状態だけが変わる)。
    let temp = TempAssets::new();
    let path = temp.path().join("data/scenario.json");
    let text = fs::read_to_string(&path).unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    v["seed"] = json!(987_654_321u64);
    fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    let seeded = World::load_from_dir(temp.path()).unwrap();
    assert_eq!(seeded.scenario().seed, 987_654_321);
    assert_eq!(seeded.data_hash(), with_units.data_hash());
    assert_ne!(seeded.rng().state(), with_units.rng().state());
}

#[test]
fn replay_on_real_assets_round_trips_and_detects_data_changes() {
    let mut world = load_real();
    let mut rec = gsg_core::ReplayRecorder::start(&mut world, 2024);
    for (tick, line) in [(0, "setowner 6 EJP"), (5, "annex WJP EJP"), (30, "setcontroller 34 EJP")] {
        while world.clock().tick < tick {
            world.step();
        }
        let ConsoleAction::Sim(cmd) = parse_console_line(&world, line).unwrap() else {
            panic!("{line} は SimCommand");
        };
        rec.apply(&mut world, cmd).unwrap();
    }
    world.step_n(18).unwrap();
    let log = rec.finish(&world);
    assert_eq!((log.end_tick, log.commands.len()), (48, 3));

    let json = log.to_json_pretty();
    let loaded = gsg_core::ReplayLog::from_json(&json).unwrap();
    let mut fresh = load_real();
    let out = gsg_core::ReplayLog::run(&mut fresh, &loaded).unwrap();
    assert_eq!(out.end_state_hash, log.end_state_hash);
    assert_eq!(fresh.state_hash(), world.state_hash());

    // アセットを 1 か所変えると DataHashMismatch。
    let temp = TempAssets::new();
    let path = temp.path().join("data/states.json");
    let mut v: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let name = v[0]["name"].as_str().unwrap().to_string();
    v[0]["name"] = json!(format!("{name}改"));
    fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    let mut changed = World::load_from_dir(temp.path()).unwrap();
    assert!(matches!(
        gsg_core::ReplayLog::run(&mut changed, &loaded),
        Err(gsg_core::ReplayError::DataHashMismatch { .. })
    ));
}

/// HoI4 マップ (ローカル・git 管理外) があれば state_hash の所要時間を表示する。
/// 自動テストでは検証しない (`cargo test -p gsg-core --release --test integration_tests hoi4_state_hash_timing -- --ignored --nocapture`)。
#[test]
#[ignore]
fn hoi4_state_hash_timing() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local_maps/hoi4_mod");
    let Ok(world) = World::load_from_dir(&dir) else {
        eprintln!("local_maps/hoi4_mod が無いのでスキップ");
        return;
    };
    let n = 1000;
    let start = std::time::Instant::now();
    let mut acc = 0u64;
    for _ in 0..n {
        acc = acc.wrapping_add(std::hint::black_box(&world).state_hash());
    }
    let per = start.elapsed() / n;
    println!(
        "HoI4: provinces={} states={} realms={} data_hash={} state_hash={} (sum {acc:x}) per call = {per:?}",
        world.provinces.len(),
        world.states.len(),
        world.realms.len(),
        gsg_core::format_hash(world.data_hash()),
        gsg_core::format_hash(world.state_hash()),
    );
}

// ---------------------------------------------------------------------------
// M4d: 架空の大陸のシナリオ (データだけで作った第二シナリオ)
// ---------------------------------------------------------------------------

fn fictional_dir() -> PathBuf {
    assets_dir().join("examples/fictional_continent")
}

fn ai_all(w: &mut World) {
    let realms: Vec<RealmId> = w.realms.iter().skip(1).map(|r| r.id).collect();
    for realm in realms {
        w.apply_command(SimCommand::SetRealmAi { realm, enabled: true }).unwrap();
    }
}

#[test]
fn fictional_continent_loads_with_types_terrains_and_two_resources() {
    let w = World::load_from_dir(fictional_dir()).unwrap();
    assert_eq!(w.realms.len() - 1, 3);
    assert!(w.catalog.unit_types.len() >= 2);
    assert!(w.catalog.terrains.len() >= 2);
    assert_eq!(w.catalog.resources.len(), 2);
    assert!(w.resources_enabled());
    // 日本の行政用語を使わない。
    let labels = &w.scenario().labels;
    for word in ["県", "地方", "都", "府", "道"] {
        assert!(!labels.province.contains(word) && !labels.state.contains(word), "{word}");
    }
    let lands = w.provinces.iter().filter(|p| p.kind == ProvinceKind::Land).count();
    assert!(lands >= 20, "{lands}");
    assert!(w.provinces.iter().skip(1).all(|p| w.province_terrain(p.id).is_some()));
}

#[test]
fn fictional_continent_ai_game_is_deterministic_and_recruits_several_types() {
    let run = || {
        let mut w = World::load_from_dir(fictional_dir()).unwrap();
        ai_all(&mut w);
        let mut hashes = Vec::new();
        for t in 0..(60 * 24) {
            w.step();
            if t % 240 == 0 {
                hashes.push(w.state_hash());
            }
        }
        (w, hashes)
    };
    let (a, ha) = run();
    let (b, hb) = run();
    assert_eq!(ha, hb);
    assert_eq!(a.state_hash(), b.state_hash());
    let types: std::collections::BTreeSet<u16> = a.units().iter().map(|u| u.unit_type.0).collect();
    assert!(types.len() >= 2, "{types:?}");

    // 途中でセーブして読み直しても、続きの軌跡は同じ。
    let mut first = World::load_from_dir(fictional_dir()).unwrap();
    ai_all(&mut first);
    for _ in 0..(20 * 24) {
        first.step();
    }
    let save = first.to_save().to_json_pretty();
    let mut loaded = World::load_from_dir(fictional_dir()).unwrap();
    loaded.apply_save(&gsg_core::WorldSave::from_json(&save).unwrap()).unwrap();
    for _ in 0..(10 * 24) {
        first.step();
        loaded.step();
        assert_eq!(first.state_hash(), loaded.state_hash());
    }
}

fn prototype_dir() -> PathBuf {
    assets_dir().join("prototype")
}

/// M4b-2 DoD: 決定・イベントを使う試作シナリオで、リプレイとセーブ → ロードの続きが一致する。
#[test]
fn prototype_events_and_decisions_are_used_and_deterministic() {
    use gsg_core::WorldEvent;
    let mut w = World::load_from_dir(prototype_dir()).unwrap();
    assert!(w.scripted().is_present());
    let mut rec = gsg_core::ReplayRecorder::start(&mut w, 11);
    // KYU だけプレイヤー (イベントは期限切れで選択肢 0 になる)。ほかは AI。
    for tag in ["EJP", "CJP", "WJP"] {
        let realm = w.realm_by_tag(tag).unwrap();
        rec.apply(&mut w, SimCommand::SetRealmAi { realm, enabled: true }).unwrap();
    }
    let kyu = w.realm_by_tag("KYU").unwrap();
    let ejp = w.realm_by_tag("EJP").unwrap();
    rec.apply(&mut w, SimCommand::DeclareWar { a: kyu, b: ejp }).unwrap();
    let mut taken = 0;
    let mut fired = 0;
    for day in 0..300u64 {
        for e in (0..24).flat_map(|_| w.step()) {
            match e {
                WorldEvent::DecisionTaken { .. } => taken += 1,
                WorldEvent::EventFired { .. } => fired += 1,
                _ => {}
            }
        }
        if day == 5 {
            rec.apply(
                &mut w,
                SimCommand::ExecuteDecision { realm: kyu, decision: "mobilization".into() },
            )
            .unwrap();
        }
        if w.match_outcome().is_some() {
            break;
        }
    }
    assert!(taken > 3 && fired > 0, "決定 {taken} / イベント {fired}");
    let log = rec.finish(&w);
    let mut again = World::load_from_dir(prototype_dir()).unwrap();
    gsg_core::ReplayLog::run(&mut again, &log).unwrap();
    assert_eq!(again.state_hash(), w.state_hash());

    // 決定の使用記録と変数が入った時点でセーブして読み直しても、続きの軌跡は同じ
    // (保留イベントを含むセーブは scripted_tests で検査している)。
    let mut first = World::load_from_dir(prototype_dir()).unwrap();
    ai_all(&mut first);
    for _ in 0..(150 * 24) {
        first.step();
    }
    let save = first.to_save().to_json_pretty();
    assert!(save.contains("decision_uses") && save.contains("war_weariness"), "決定が使われていない");
    let mut loaded = World::load_from_dir(prototype_dir()).unwrap();
    loaded.apply_save(&gsg_core::WorldSave::from_json(&save).unwrap()).unwrap();
    for _ in 0..(30 * 24) {
        first.step();
        loaded.step();
        assert_eq!(first.state_hash(), loaded.state_hash());
    }
}

/// 試作シナリオ: どの陸プロヴィンスからも、ほかのすべての陸プロヴィンスへ陸路 (海峡を含む) で
/// 行ける (島を分けても行けない県が無い = 膠着しない)。分けた島は「島」の地形で、海峡だけでつながる。
#[test]
fn prototype_every_land_province_reaches_every_other() {
    let w = World::load_from_dir(prototype_dir()).unwrap();
    let graph = w.adjacency();
    let land: Vec<ProvinceId> = w
        .provinces
        .iter()
        .skip(1)
        .filter(|p| p.kind == ProvinceKind::Land)
        .map(|p| p.id)
        .collect();
    assert!(land.len() >= 53, "47 都道府県 + 分けた島 + 北海道の分割: {}", land.len());
    for &start in &land {
        let mut seen = vec![false; w.provinces.len()];
        seen[usize::from(start.0)] = true;
        let mut stack = vec![start];
        while let Some(p) = stack.pop() {
            for e in graph.neighbors(p) {
                let i = usize::from(e.to.0);
                if !seen[i] && w.provinces[i].kind == ProvinceKind::Land {
                    seen[i] = true;
                    stack.push(e.to);
                }
            }
        }
        let missing: Vec<u16> = land.iter().filter(|p| !seen[usize::from(p.0)]).map(|p| p.0).collect();
        assert!(missing.is_empty(), "{} から行けない県: {missing:?}", start.0);
    }
    for name in ["佐渡島", "対馬", "淡路島", "奄美大島"] {
        let p = w.provinces.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("{name} が無い"));
        assert_eq!(w.province_terrain(p.id).map(|t| t.id.as_str()), Some("island"), "{name}");
        let edges = graph.neighbors(p.id);
        assert!(!edges.is_empty(), "{name} に海峡が無い");
        assert!(edges.iter().all(|e| e.kind == EdgeKind::Strait), "{name} は海峡だけでつながる");
    }
}

/// 試作シナリオ: 北海道は 道南 (渡島半島)・道央・道東 の 3 県に分かれ、どれも 北海道 地方に属する。
/// 道央 は両方と陸で接し、道南 と 道東 は接しない。青函海峡は 道南–青森県 で、道央 は本州と直接つながらない。
#[test]
fn prototype_hokkaido_is_split_into_three_provinces() {
    let w = World::load_from_dir(prototype_dir()).unwrap();
    let graph = w.adjacency();
    let by_name = |name: &str| w.provinces.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("{name} が無い")).id;
    let (doo, donan, doto, aomori) = (by_name("道央"), by_name("道南"), by_name("道東"), by_name("青森県"));
    assert_eq!(doo, ProvinceId(1), "道央 は旧 北海道 の id を引き継ぐ");
    assert!(w.provinces.iter().all(|p| p.name != "北海道"));
    let edge = |a: ProvinceId, b: ProvinceId| graph.neighbors(a).iter().find(|e| e.to == b).map(|e| e.kind);
    assert_eq!(edge(doo, donan), Some(EdgeKind::Land));
    assert_eq!(edge(doo, doto), Some(EdgeKind::Land));
    assert_eq!(edge(donan, doto), None);
    assert_eq!(edge(donan, aomori), Some(EdgeKind::Strait));
    assert_eq!(edge(doo, aomori), None);
    let state = w.provinces[usize::from(doo.0)].state_id;
    for p in [donan, doto] {
        assert_eq!(w.provinces[usize::from(p.0)].state_id, state, "同じ 北海道 地方");
    }
    assert_eq!(w.province_terrain(donan).map(|t| t.id.as_str()), Some("mountains"));
    assert_eq!(w.province_terrain(doto).map(|t| t.id.as_str()), Some("plains"));
}

// ---------------------------------------------------------------------------
// M7a: シナリオの表示名・バージョン・区分
// ---------------------------------------------------------------------------

/// 同梱シナリオの `display` と `data_hash` の組。
///
/// `data_hash` だけが変わって失敗したら、そのシナリオのルールかバランスを変えたということ。
/// `display.version` を上げるかどうかを決めてから (上げ方は `docs/scenario_quickstart.md`)、この表を直す。
#[test]
fn bundled_scenarios_pin_display_and_data_hash_together() {
    use gsg_core::ScenarioCategory::Light;
    let table = [
        ("prototype", "シンプルモード", "1.1", Light, "0x3586c1c8eed151c5"),
        ("japan_regions", "日本 8 地方", "1.1", Light, "0x84496a68bf4c1941"),
        ("examples/fictional_continent", "架空の大陸", "0.9", Light, "0xb1a464a88c0645b6"),
    ];
    for (dir, name, version, category, hash) in table {
        let path = assets_dir().join(dir);
        let world = World::load_from_dir(&path).unwrap_or_else(|e| panic!("{dir}: {e}"));
        let display = world.scenario().display.clone().unwrap_or_else(|| panic!("{dir}: display がない"));
        let actual = (
            display.name.as_str(),
            display.version.as_deref(),
            display.category,
            gsg_core::format_hash(world.data_hash()),
        );
        assert_eq!(
            actual,
            (name, Some(version), Some(category), hash.to_string()),
            "assets/{dir}: data_hash か display が変わった。ルールやバランスを変えたなら scenario.json の \
             display.version を上げるかどうかを決め、この表を直すこと (docs/scenario_quickstart.md)"
        );
        // 地図をロードせずに読んでも同じ。
        assert_eq!(gsg_core::load_scenario_display(&path).unwrap(), Some(display));
    }
    // 回帰テスト用のベースラインには書かない。
    assert_eq!(load_real().scenario().display, None);
    assert_eq!(gsg_core::load_scenario_display(assets_dir()).unwrap(), None);
    assert_eq!(gsg_core::load_scenario_display(assets_dir().join("no_such_scenario")).unwrap(), None);
}

/// `display` はハッシュの対象外なので、名前やバージョンだけを変えた後も、前のセーブとリプレイが読める。
#[test]
fn display_changes_keep_hashes_saves_and_replays() {
    let write = |display: Option<Value>| {
        let temp = TempAssets::new();
        let path = temp.path().join("data/scenario.json");
        let mut v: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        if let Some(d) = display {
            v["display"] = d;
        }
        fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        temp
    };
    let mut old = World::load_from_dir(write(None).path()).unwrap();
    let mut rec = gsg_core::ReplayRecorder::start(&mut old, 7);
    let start_hash = old.state_hash();
    old.step_n(30).unwrap();
    let (ejp, wjp) = (cid(&old, "EJP"), cid(&old, "WJP"));
    rec.apply(&mut old, SimCommand::DeclareWar { a: ejp, b: wjp }).unwrap();
    old.step_n(18).unwrap();
    let save = old.to_save().to_json_pretty();
    let log = rec.finish(&old);

    for display in [
        json!({ "name": "A", "version": "1.0", "category": "light" }),
        json!({ "name": "B", "version": "1.0", "category": "light" }),
        json!({ "name": "A", "version": "2.3", "category": "light" }),
        json!({ "name": "A", "version": "1.0", "category": "full" }),
        json!({ "name": "A", "version": "1.0.0" }),
        json!({ "name": "A" }),
        json!({ "name": "A", "sea_color": [1, 2, 3] }),
    ] {
        let mut new = World::load_from_dir(write(Some(display.clone())).path()).unwrap();
        assert!(new.scenario().display.is_some());
        assert_eq!(new.data_hash(), old.data_hash(), "{display}");
        new.reseed(7);
        assert_eq!(new.state_hash(), start_hash, "{display}");
        gsg_core::ReplayLog::run(&mut new, &log).unwrap();
        assert_eq!(new.state_hash(), old.state_hash(), "{display}");
        let mut loaded = World::load_from_dir(write(Some(display)).path()).unwrap();
        loaded.apply_save(&gsg_core::WorldSave::from_json(&save).unwrap()).unwrap();
        assert_eq!(loaded.state_hash(), old.state_hash());
    }
}

// ---------------------------------------------------------------------------
// M7a-2: 首都陥落のデバフ (`capital_lost`) は、自国の本来の首都だけで付け外しする
// ---------------------------------------------------------------------------

/// 同梱データで「A が B を滅ぼして B の本来の首都を取り込み、A と C が戦争中」の状況を作ったもの。
struct CapitalCase {
    scenario: &'static str,
    w: World,
    a: RealmId,
    c: RealmId,
    /// A の本来の首都。
    own: ProvinceId,
    /// A が取り込んだ B の本来の首都。
    taken: ProvinceId,
}

impl CapitalCase {
    fn all() -> [CapitalCase; 2] {
        [
            Self::new("prototype", ["EJP", "CJP", "WJP"]),
            Self::new("japan_regions", ["KYU", "SHK", "CHG"]),
        ]
    }

    fn new(scenario: &'static str, tags: [&str; 3]) -> Self {
        let mut w = World::load_from_dir(assets_dir().join(scenario)).unwrap();
        let [a, b, c] = tags.map(|t| cid(&w, t));
        let (own, taken) = (w.original_capital(a).unwrap(), w.original_capital(b).unwrap());
        // 県を取り返したり戦闘を始めたりしないよう、部隊はすべて解散する。
        for unit in w.units().iter().map(|u| u.id).collect::<Vec<_>>() {
            w.apply_command(SimCommand::DisbandUnit { unit }).unwrap();
        }
        // B だけを AI にする (AI は陸地をすべて失うと日次処理で降伏する)。所有は書き換えない。
        w.apply_command(SimCommand::SetRealmAi { realm: b, enabled: true }).unwrap();
        w.apply_command(SimCommand::DeclareWar { a, b }).unwrap();
        let lands: Vec<ProvinceId> = w
            .provinces
            .iter()
            .filter(|p| p.kind == ProvinceKind::Land && p.controller == Some(b))
            .map(|p| p.id)
            .collect();
        for p in lands {
            w.apply_command(SimCommand::SetController { province: p, realm: a }).unwrap();
        }
        w.step_n(24).unwrap();
        assert!(w.eliminated_realms().contains(&b), "{scenario}: B が降伏した");
        assert_eq!(w.province_owner(taken), a, "{scenario}: B の本来の首都は A の所有になった");
        assert!(!w.has_active_modifier(a, "capital_lost"), "{scenario}");
        w.apply_command(SimCommand::DeclareWar { a: c, b: a }).unwrap();
        CapitalCase { scenario, w, a, c, own, taken }
    }

    fn seize(&mut self, province: ProvinceId, by: RealmId) {
        self.w.apply_command(SimCommand::SetController { province, realm: by }).unwrap();
        assert_eq!(self.w.province(province).unwrap().controller, Some(by), "{}", self.scenario);
    }

    /// A に付いている `capital_lost` が外れる日 (付いていなければ `None`)。
    fn until_day(&self) -> Option<u64> {
        self.w
            .realm_active_modifiers(self.a)
            .into_iter()
            .find(|(m, _)| m.id == "capital_lost")
            .map(|(_, active)| active.until_day.expect("90 日の期限がある"))
    }
}

/// 両方のシナリオの結果を並べる (片方だけの失敗も分かるようにする)。
fn capital_results<T>(mut run: impl FnMut(&mut CapitalCase) -> T) -> Vec<(&'static str, T)> {
    CapitalCase::all().iter_mut().map(|case| (case.scenario, run(case))).collect()
}

/// 不具合 1: 取り込んだ他国の首都を奪われても、自国の `capital_lost` は付かない。
#[test]
fn losing_an_absorbed_capital_does_not_add_capital_lost() {
    let got = capital_results(|case| {
        case.seize(case.taken, case.c);
        case.until_day().is_some()
    });
    assert_eq!(got, [("prototype", false), ("japan_regions", false)], "(シナリオ, デバフが付いたか)");
}

/// 不具合 2: 自国の首都を失っている間に、取り込んだ他国の首都を取り返しても、`capital_lost` は外れない。
#[test]
fn retaking_an_absorbed_capital_keeps_capital_lost() {
    let got = capital_results(|case| {
        case.seize(case.own, case.c);
        assert!(case.until_day().is_some(), "{}: 自国の首都を失った", case.scenario);
        case.seize(case.taken, case.c);
        case.seize(case.taken, case.a);
        case.until_day().is_some()
    });
    assert_eq!(got, [("prototype", true), ("japan_regions", true)], "(シナリオ, デバフが残っているか)");
}

/// 不具合 3: 自国の首都を失っている間に、取り込んだ他国の首都も奪われても、`capital_lost` の期限は延びない。
#[test]
fn losing_an_absorbed_capital_does_not_extend_capital_lost() {
    let got = capital_results(|case| {
        case.seize(case.own, case.c);
        let before = case.until_day().expect("自国の首都を失った");
        case.w.step_n(24 * 10).unwrap();
        assert_eq!(case.until_day(), Some(before), "{}: 日が進んでも期限は同じ", case.scenario);
        case.seize(case.taken, case.c);
        case.until_day().map(|until| until - before)
    });
    assert_eq!(got, [("prototype", Some(0)), ("japan_regions", Some(0))], "(シナリオ, 延びた日数)");
}

/// 正しい動作: 自国の本来の首都を奪われると 90 日の期限で付き、取り返すとすぐに外れる。
#[test]
fn losing_and_retaking_the_own_capital_toggles_capital_lost() {
    let got = capital_results(|case| {
        case.w.step_n(24 * 3).unwrap();
        let today = case.w.clock().day_index();
        case.seize(case.own, case.c);
        let days = case.until_day().map(|until| until - today);
        case.seize(case.own, case.a);
        (days, case.until_day())
    });
    let want = (Some(90), None);
    assert_eq!(got, [("prototype", want), ("japan_regions", want)], "(シナリオ, (期限までの日数, 奪還後))");
}
