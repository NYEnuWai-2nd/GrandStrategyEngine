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
    autocomplete_candidates, help_text, parse_console_line, AdjacencyGraph, Command, CommandError,
    CommandResult, ConsoleAction, CountryId, EdgeKind, LoadError, MapMode, ParseError, PathResult,
    Pathfinder, ProvinceId, StateId, World, WorldEvent, HIERARCHY_FLAG_OCCUPIED,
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

fn cid(world: &World, tag: &str) -> CountryId {
    world
        .country_by_tag(tag)
        .unwrap_or_else(|| panic!("国タグ {tag} がありません"))
}

/// 1 行をパースして実アセットを対象に適用する。
fn run(world: &mut World, line: &str) -> CommandResult {
    let action = parse_console_line(world, line).unwrap_or_else(|e| panic!("parse `{line}`: {e}"));
    match action {
        ConsoleAction::Command(cmd) => world
            .apply_command(cmd, Some(&assets_dir()))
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
    assert_eq!(world.countries.len(), 4); // NONE + EJP / WJP / KYU
    assert_eq!(world.countries[0].tag, "NONE");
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
            assert_eq!(world.provinces[pid.0 as usize].state_id, state.id);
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
    let ejp_color = world.countries[ejp.0 as usize].color;

    world.lookup_dirty = false;
    run(&mut world, "setcontroller 34 EJP");

    assert!(world.lookup_dirty);
    assert_eq!(world.province_owner(ProvinceId(34)), wjp);
    assert_eq!(world.provinces[34].controller, ejp);

    let primary = world.build_primary_lut();
    assert_eq!(px(&primary, 34)[3], 255); // 占領斜線 ON
    assert_eq!(&px(&primary, 34)[..3], &world.countries[wjp.0 as usize].color);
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
    assert_eq!(world.provinces[34].controller, ejp);
    for id in [31u16, 32, 33, 35] {
        assert_eq!(world.province_owner(ProvinceId(id)), kyu);
        assert_eq!(world.provinces[id as usize].controller, kyu);
    }
}

#[test]
fn annex_transfers_states_and_provinces() {
    let mut world = load_real();
    let ejp = cid(&world, "EJP");
    let wjp = cid(&world, "WJP");

    let result = run(&mut world, "annex WJP EJP");
    assert_eq!(
        result.events,
        vec![WorldEvent::CountryAnnexed {
            target: wjp,
            by: ejp,
            states_transferred: 3,
            provinces_transferred: 16,
        }]
    );

    for state in world.states.iter().skip(1) {
        assert_ne!(state.owner, wjp, "ステート {} が WJP 所有のまま", state.id);
    }
    for province in world.provinces.iter().skip(1) {
        assert_ne!(
            province.controller, wjp,
            "プロヴィンス {} が WJP 占領のまま",
            province.id
        );
    }
    for id in 24u16..=39 {
        assert_eq!(world.provinces[id as usize].controller, ejp);
    }
}

#[test]
fn map_modes_switch_lut_colors_and_hatching() {
    let mut world = load_real();
    let wjp = cid(&world, "WJP");
    run(&mut world, "setcontroller 34 EJP");

    let cases = [
        ("country", MapMode::Country),
        ("state", MapMode::State),
        ("province", MapMode::Province),
    ];
    for (name, mode) in cases {
        run(&mut world, &format!("mapmode {name}"));
        assert_eq!(world.map_mode, mode);
        let primary = world.build_primary_lut();

        let expected_rgb = match mode {
            MapMode::Country => world.countries[wjp.0 as usize].color,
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
}

// ---------------------------------------------------------------------------
// 3. アンチエイリアス混入検知 & Staging リロード安全性
// ---------------------------------------------------------------------------

#[test]
fn antialiased_pixel_is_rejected_and_world_is_untouched() {
    let temp = TempAssets::new();
    let mut world = World::load_from_dir(temp.path()).unwrap();
    world.map_mode = MapMode::Province;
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
    assert_eq!(world.map_mode, MapMode::Province);
    assert_eq!(world.provinces[34].controller, cid(&world, "EJP"));
}

#[test]
fn broken_json_reload_keeps_world_untouched() {
    let temp = TempAssets::new();
    let mut world = World::load_from_dir(temp.path()).unwrap();
    world.map_mode = MapMode::State;
    let before_debug = format!("{world:?}");
    let before_grid = world.id_grid.clone();

    fs::write(temp.path().join("data/states.json"), "[]garbage").unwrap();
    assert!(matches!(
        world.reload_from_dir(temp.path()),
        Err(LoadError::Json { .. })
    ));

    assert_eq!(format!("{world:?}"), before_debug);
    assert_eq!(world.id_grid, before_grid);
    assert_eq!(world.map_mode, MapMode::State);
}

#[test]
fn successful_reload_preserves_map_mode_and_marks_dirty() {
    let temp = TempAssets::new();
    let mut world = World::load_from_dir(temp.path()).unwrap();
    world.map_mode = MapMode::Province;
    world.id_texture_dirty = false;
    world.lookup_dirty = false;

    // 正常な変更(国の色)を加えた JSON を書き込む。
    let countries_path = temp.path().join("data/countries.json");
    let text = fs::read_to_string(&countries_path).unwrap();
    let mut value: Value = serde_json::from_str(&text).unwrap();
    value[0]["color"] = json!([9, 8, 7]);
    fs::write(&countries_path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

    let events = world.reload_from_dir(temp.path()).unwrap();
    assert_eq!(events, vec![WorldEvent::WorldReloaded]);
    assert_eq!(world.map_mode, MapMode::Province);
    assert!(world.id_texture_dirty);
    assert!(world.lookup_dirty);
    assert_eq!(world.countries[1].color, [9, 8, 7]);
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

    assert_eq!(parse_console_line(&world, "help").unwrap(), ConsoleAction::Help);
    assert_eq!(parse_console_line(&world, "?").unwrap(), ConsoleAction::Help);
    assert_eq!(parse_console_line(&world, "HELP").unwrap(), ConsoleAction::Help);
    assert_eq!(parse_console_line(&world, "clear").unwrap(), ConsoleAction::Clear);
    assert_eq!(parse_console_line(&world, "cls").unwrap(), ConsoleAction::Clear);
    assert_eq!(parse_console_line(&world, "CLS").unwrap(), ConsoleAction::Clear);
    assert_eq!(
        parse_console_line(&world, "info").unwrap(),
        ConsoleAction::Info(None)
    );
    assert_eq!(
        parse_console_line(&world, "info 34").unwrap(),
        ConsoleAction::Info(Some(ProvinceId(34)))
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
            ConsoleAction::Command(gsg_core::Command::SetOwner {
                state: StateId(6),
                country: ejp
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
            ConsoleAction::Command(gsg_core::Command::SetController {
                province: ProvinceId(34),
                country: ejp
            }),
            "line: {line}"
        );
    }

    for line in ["annex WJP EJP", "ANNEX wjp ejp", "  annex   WJP   EJP  "] {
        assert_eq!(
            parse_console_line(&world, line).unwrap(),
            ConsoleAction::Command(gsg_core::Command::Annex {
                target: wjp,
                by: ejp
            }),
            "line: {line}"
        );
    }

    for (line, mode) in [
        ("mapmode country", MapMode::Country),
        ("MAPMODE Country", MapMode::Country),
        ("mapmode state", MapMode::State),
        ("map_mode Province", MapMode::Province),
        ("  map_mode   state  ", MapMode::State),
    ] {
        assert_eq!(
            parse_console_line(&world, line).unwrap(),
            ConsoleAction::Command(gsg_core::Command::SetMapMode(mode)),
            "line: {line}"
        );
    }

    assert_eq!(
        parse_console_line(&world, "reload").unwrap(),
        ConsoleAction::Command(gsg_core::Command::ReloadData)
    );
    assert_eq!(
        parse_console_line(&world, "ReLoad").unwrap(),
        ConsoleAction::Command(gsg_core::Command::ReloadData)
    );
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
        "mapmode",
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
        "help x",
        "? x",
        "clear x",
        "cls x",
        "reload x",
        "info 1 2",
        "setowner 6 EJP x",
        "setcontroller 34 EJP x",
        "annex WJP EJP KYU",
        "mapmode state x",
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

    // 未知の国タグ・マップモード。
    assert_eq!(
        parse_console_line(&world, "setowner 6 ZZZ"),
        Err(ParseError::UnknownCountryTag("ZZZ".to_string()))
    );
    assert_eq!(
        parse_console_line(&world, "setcontroller 34 ZZZ"),
        Err(ParseError::UnknownCountryTag("ZZZ".to_string()))
    );
    assert_eq!(
        parse_console_line(&world, "annex ZZZ EJP"),
        Err(ParseError::UnknownCountryTag("ZZZ".to_string()))
    );
    assert_eq!(
        parse_console_line(&world, "annex WJP ZZZ"),
        Err(ParseError::UnknownCountryTag("ZZZ".to_string()))
    );
    assert_eq!(
        parse_console_line(&world, "mapmode terrain"),
        Err(ParseError::UnknownMapMode("terrain".to_string()))
    );
}

#[test]
fn autocomplete_first_token_offers_canonical_commands_only() {
    let world = load_real();
    let all = vec![
        "adj",
        "annex",
        "clear",
        "help",
        "info",
        "mapmode",
        "path",
        "pause",
        "reload",
        "setcontroller",
        "setowner",
        "speed",
        "tick",
    ];
    assert_eq!(autocomplete_candidates(&world, ""), all);
    assert_eq!(autocomplete_candidates(&world, "   "), all);
    assert_eq!(
        autocomplete_candidates(&world, "se"),
        vec!["setcontroller", "setowner"]
    );
    assert_eq!(
        autocomplete_candidates(&world, "setc"),
        vec!["setcontroller"]
    );
    assert_eq!(
        autocomplete_candidates(&world, "s"),
        vec!["setcontroller", "setowner", "speed"]
    );
    assert_eq!(autocomplete_candidates(&world, "m"), vec!["mapmode"]);
    assert_eq!(autocomplete_candidates(&world, "he"), vec!["help"]);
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

    // マップモード。
    assert_eq!(
        autocomplete_candidates(&world, "mapmode "),
        vec![
            "mapmode country",
            "mapmode province",
            "mapmode state"
        ]
    );
    assert_eq!(
        autocomplete_candidates(&world, "map_mode p"),
        vec!["map_mode province"]
    );
    assert_eq!(
        autocomplete_candidates(&world, "mapmode CO"),
        vec!["mapmode country"]
    );

    // 未知コマンド・過剰な引数位置は候補なし。
    assert!(autocomplete_candidates(&world, "foo ").is_empty());
    assert!(autocomplete_candidates(&world, "reload ").is_empty());
    assert!(autocomplete_candidates(&world, "help ").is_empty());
}

#[test]
fn help_text_lists_canonical_commands_and_examples() {
    let help = help_text();
    for command in [
        "help",
        "clear",
        "info",
        "setowner",
        "setcontroller",
        "annex",
        "mapmode",
        "reload",
    ] {
        assert!(help.contains(command), "help に {command} がありません");
    }
    for example in [
        "setowner 6 EJP",
        "setcontroller 34 EJP",
        "annex WJP EJP",
        "mapmode state",
        "reload",
    ] {
        assert!(help.contains(example), "help に例 {example} がありません");
    }
    assert!(help.contains("set_owner") && help.contains("set_controller"));
    assert!(help.contains("map_mode"));
}

// ---------------------------------------------------------------------------
// 5. Milestone 2: 時間進行・隣接グラフ・A* 経路探索の結合検証
// ---------------------------------------------------------------------------

fn path_ids(result: &PathResult) -> Vec<u16> {
    result.provinces.iter().map(|p| p.0).collect()
}

/// `path ... same_owner` 相当の通行条件 (始点の controller と同じ県のみ通れる)。
fn same_controller(world: &World, start: ProvinceId) -> impl Fn(ProvinceId) -> bool + '_ {
    let start_controller = world.provinces[start.0 as usize].controller;
    move |p: ProvinceId| {
        world
            .province(p)
            .is_some_and(|province| province.controller == start_controller)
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
    assert!(world.clock().paused);
    assert_eq!(world.clock().format_datetime(), "1936-01-01 00:00");

    // 1/31 23:00 (= 30 日 + 23 時間) まで進める。
    let first = run(&mut world, "tick 743");
    assert_eq!(world.clock().tick, 743);
    assert_eq!(world.clock().format_datetime(), "1936-01-31 23:00");
    // 1/2..=1/31 の 30 日分の DayChanged と最後の TickAdvanced のみ (月跨ぎなし)。
    assert_eq!(first.events.len(), 31);
    assert_eq!(
        first
            .events
            .iter()
            .filter(|e| matches!(e, WorldEvent::DayChanged { .. }))
            .count(),
        30
    );
    assert!(!first
        .events
        .iter()
        .any(|e| matches!(e, WorldEvent::MonthChanged { .. })));
    assert_eq!(
        first.events.first(),
        Some(&WorldEvent::DayChanged {
            year: 1936,
            month: 1,
            day: 2
        })
    );
    assert_eq!(
        first.events.last(),
        Some(&WorldEvent::TickAdvanced { tick: 743 })
    );

    world.id_texture_dirty = false;
    world.lookup_dirty = false;

    // 23:00 -> 24:00 で日付と月が同時に替わる。
    let second = world
        .apply_command(Command::AdvanceTicks(1), None)
        .unwrap();
    assert_eq!(
        second.events,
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
}

#[test]
fn japan_straits_link_hokkaido_to_okinawa_through_seam_pairs() {
    let world = load_real();
    // コンソールの `path` パースから経路探索までの結合。
    assert_eq!(
        parse_console_line(&world, "path 1 47").unwrap(),
        ConsoleAction::Path {
            from: ProvinceId(1),
            to: ProvinceId(47),
            same_owner: false
        }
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

    run(&mut world, "tick 100");
    run(&mut world, "pause"); // 一時停止 -> 再生
    run(&mut world, "speed 4");
    run(&mut world, "setcontroller 34 EJP");
    assert_eq!(world.clock().tick, 100);
    assert!(!world.clock().paused);
    assert_eq!(world.clock().speed, 4);

    let before_debug = format!("{world:?}");
    let before_clock = *world.clock();
    let before_adjacency = world.adjacency().clone();
    let before_controllers: Vec<CountryId> =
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

    // `ReloadData` コマンド経由でも同じ検証エラーでロールバックする。
    fs::write(&adjacencies, r#"[{"from":1,"to":48,"kind":"strait"}]"#).unwrap();
    assert!(matches!(
        world.apply_command(Command::ReloadData, Some(temp.path())),
        Err(CommandError::Reload(
            LoadError::UnknownAdjacencyProvince { .. }
        ))
    ));
    assert_eq!(format!("{world:?}"), before_debug);

    // 正常なファイルならグラフだけが差し替わり、clock は引き継がれる。
    fs::write(&adjacencies, r#"[{"from":1,"to":3,"kind":"canal"}]"#).unwrap();
    assert_eq!(
        world.reload_from_dir(temp.path()).unwrap(),
        vec![WorldEvent::WorldReloaded]
    );
    assert_eq!(*world.clock(), before_clock);
    assert_ne!(world.adjacency(), &before_adjacency);
    assert_eq!(edge_kind(&world, 1, 3), Some(EdgeKind::Canal));
    assert_eq!(world.provinces[34].controller, wjp, "リロードで占領は破棄");
}

#[test]
fn same_owner_route_reroutes_then_breaks_after_setcontroller() {
    let mut world = load_real();
    let ejp = cid(&world, "EJP");
    let kyu = cid(&world, "KYU");
    let mut pathfinder = Pathfinder::new();

    assert_eq!(world.provinces[1].controller, ejp);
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
            Command::SetController {
                province: ProvinceId(5),
                country: kyu,
            },
            None,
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
        .all(|p| world.provinces[p.0 as usize].controller == ejp));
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
            Command::SetController {
                province: ProvinceId(2),
                country: kyu,
            },
            None,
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
