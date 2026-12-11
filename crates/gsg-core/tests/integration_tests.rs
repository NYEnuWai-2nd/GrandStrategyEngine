//! gsg-core の外部結合テスト。
//!
//! - 実アセット(`assets/`)の完全整合性
//! - 実日本マップ上のコマンド状態遷移と LUT 検証
//! - アンチエイリアス混入検知と Staging リロードの安全性
//! - コンソールパーサー / オートコンプリートの網羅検証

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use gsg_core::{
    autocomplete_candidates, help_text, parse_console_line, CommandResult, ConsoleAction,
    CountryId, LoadError, MapMode, ParseError, ProvinceId, StateId, World, WorldEvent,
    HIERARCHY_FLAG_OCCUPIED,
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
        "annex",
        "clear",
        "help",
        "info",
        "mapmode",
        "reload",
        "setcontroller",
        "setowner",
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
    assert_eq!(autocomplete_candidates(&world, "s"), vec!["setcontroller", "setowner"]);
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
