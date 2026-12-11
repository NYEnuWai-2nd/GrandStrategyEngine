//! `assets/` ディレクトリからの厳格ローダーとホットリロード。
//!
//! 読み込み対象:
//! - `data/countries.json`, `data/states.json`, `data/provinces.json`
//! - `data/adjacencies.json` (任意。無ければ陸路のみ)
//! - `map/japan_provinces.png` (8bit RGB PNG)

use std::collections::BTreeMap;
use std::path::Path;

use image::DynamicImage;
use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::adjacency::{AdjacencyEntry, AdjacencyGraph};
use crate::types::{
    Country, CountryId, LoadError, MapMode, Province, ProvinceId, State, StateId, WorldEvent,
};
use crate::world::World;

pub const COUNTRIES_FILE: &str = "data/countries.json";
pub const STATES_FILE: &str = "data/states.json";
pub const PROVINCES_FILE: &str = "data/provinces.json";
pub const ADJACENCIES_FILE: &str = "data/adjacencies.json";
pub const MAP_FILE: &str = "map/japan_provinces.png";

#[derive(Deserialize)]
struct CountryDef {
    tag: String,
    name: String,
    color: [u8; 3],
}

#[derive(Deserialize)]
struct StateDef {
    id: u16,
    name: String,
    owner: String,
    color: [u8; 3],
}

#[derive(Deserialize)]
struct ProvincesFile {
    sea_rgb: [u8; 3],
    #[serde(default)]
    wrap_x: bool,
    #[serde(default)]
    wrap_y: bool,
    provinces: Vec<ProvinceDef>,
}

#[derive(Deserialize)]
struct ProvinceDef {
    id: u16,
    name: String,
    rgb: [u8; 3],
    state_id: u16,
    #[serde(default)]
    controller: Option<String>,
}

fn parse_json<T: DeserializeOwned>(file: String, text: &str) -> Result<T, LoadError> {
    // Windows のエディタが付ける UTF-8 BOM を許容する。
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    serde_json::from_str(text).map_err(|e| LoadError::Json {
        file,
        line: e.line(),
        column: e.column(),
        message: e.to_string(),
    })
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, LoadError> {
    let file = path.display().to_string();
    let text = std::fs::read_to_string(path).map_err(|source| LoadError::Io {
        file: file.clone(),
        source,
    })?;
    parse_json(file, &text)
}

/// ファイルが存在しない (`NotFound`) ときのみ `None`。それ以外の IO・JSON エラーは `Err`。
fn read_optional_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, LoadError> {
    let file = path.display().to_string();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(LoadError::Io { file, source }),
    };
    parse_json(file, &text).map(Some)
}

#[derive(Copy, Clone)]
enum IdKind {
    State,
    Province,
}

/// ID `1..=N` の連番であることを検証し、ID 順に並べ替えて返す。
fn order_by_id<T>(
    kind: IdKind,
    defs: Vec<T>,
    id_of: impl Fn(&T) -> u16,
) -> Result<Vec<T>, LoadError> {
    let mut map = BTreeMap::new();
    for def in defs {
        let id = id_of(&def);
        if id == 0 {
            return Err(match kind {
                IdKind::State => LoadError::ZeroStateId,
                IdKind::Province => LoadError::ZeroProvinceId,
            });
        }
        if map.insert(id, def).is_some() {
            return Err(match kind {
                IdKind::State => LoadError::DuplicateStateId(id),
                IdKind::Province => LoadError::DuplicateProvinceId(id),
            });
        }
    }
    for (expected, &found) in (1u32..).zip(map.keys()) {
        if u32::from(found) != expected {
            // expected <= found <= u16::MAX
            let expected = expected as u16;
            return Err(match kind {
                IdKind::State => LoadError::MissingStateId(expected),
                IdKind::Province => LoadError::MissingProvinceId(expected),
            });
        }
    }
    Ok(map.into_values().collect())
}

fn check_count(kind: &'static str, count: usize) -> Result<(), LoadError> {
    if count > usize::from(u16::MAX) {
        Err(LoadError::TooManyEntries { kind, count })
    } else {
        Ok(())
    }
}

/// JSON 3 種から(画像なしの)ワールドを構築・検証する。
fn build_world(
    country_defs: Vec<CountryDef>,
    state_defs: Vec<StateDef>,
    provinces_file: ProvincesFile,
) -> Result<World, LoadError> {
    let sea_rgb = provinces_file.sea_rgb;
    let mut world = World::empty(sea_rgb);
    world.wrap_x = provinces_file.wrap_x;
    world.wrap_y = provinces_file.wrap_y;

    // --- countries ---
    check_count("countries", country_defs.len())?;
    for (index, def) in country_defs.into_iter().enumerate() {
        let tag = def.tag.trim().to_uppercase();
        if tag.is_empty() {
            return Err(LoadError::EmptyCountryTag { index });
        }
        if tag == "NONE" {
            return Err(LoadError::ReservedCountryTag);
        }
        let id = CountryId(world.countries.len() as u16);
        if world.tag_to_country.insert(tag.clone(), id).is_some() {
            return Err(LoadError::DuplicateCountryTag { tag });
        }
        world.countries.push(Country {
            id,
            tag,
            name: def.name,
            color: def.color,
        });
    }

    // --- states ---
    check_count("states", state_defs.len())?;
    for def in order_by_id(IdKind::State, state_defs, |d| d.id)? {
        let owner =
            world
                .country_by_tag(&def.owner)
                .ok_or_else(|| LoadError::UnknownStateOwner {
                    state: def.id,
                    tag: def.owner.clone(),
                })?;
        world.states.push(State {
            id: StateId(def.id),
            name: def.name,
            owner,
            color: def.color,
            provinces: Vec::new(),
        });
    }

    // --- provinces ---
    check_count("provinces", provinces_file.provinces.len())?;
    for def in order_by_id(IdKind::Province, provinces_file.provinces, |d| d.id)? {
        let state_idx = usize::from(def.state_id);
        if def.state_id == 0 || state_idx >= world.states.len() {
            return Err(LoadError::UnknownProvinceState {
                province: def.id,
                state_id: def.state_id,
            });
        }
        let controller =
            match &def.controller {
                Some(tag) => world.country_by_tag(tag).ok_or_else(|| {
                    LoadError::UnknownProvinceController {
                        province: def.id,
                        tag: tag.clone(),
                    }
                })?,
                None => world.states[state_idx].owner,
            };
        if def.rgb == sea_rgb {
            return Err(LoadError::ProvinceRgbIsSea {
                province: def.id,
                rgb: def.rgb,
            });
        }
        let id = ProvinceId(def.id);
        if let Some(first) = world.rgb_to_province.insert(def.rgb, id) {
            return Err(LoadError::DuplicateProvinceRgb {
                rgb: def.rgb,
                first: first.0,
                second: def.id,
            });
        }
        world.states[state_idx].provinces.push(id);
        world.provinces.push(Province {
            id,
            name: def.name,
            rgb: def.rgb,
            state_id: StateId(def.state_id),
            controller,
        });
    }
    Ok(world)
}

/// PNG を読み、全ピクセルを走査して `id_grid` を構築する。
fn load_id_grid(world: &mut World, path: &Path) -> Result<(), LoadError> {
    let file = path.display().to_string();
    let img = match image::open(path) {
        Ok(img) => img,
        Err(image::ImageError::IoError(source)) => return Err(LoadError::Io { file, source }),
        Err(e) => {
            return Err(LoadError::Image {
                file,
                message: e.to_string(),
            })
        }
    };
    let rgb = match img {
        DynamicImage::ImageRgb8(buf) => buf,
        other => {
            return Err(LoadError::UnsupportedImageFormat {
                file,
                found: format!("{:?}", other.color()),
            })
        }
    };
    let (width, height) = rgb.dimensions();
    if width == 0 || height == 0 {
        return Err(LoadError::InvalidImageSize {
            file,
            width,
            height,
        });
    }

    let w = width as usize;
    let mut grid: Vec<u16> = Vec::with_capacity(w * height as usize);
    let mut last: Option<([u8; 3], u16)> = None;
    for (i, px) in rgb.pixels().enumerate() {
        let color = px.0;
        let id = match last {
            Some((c, id)) if c == color => id,
            _ => match world.rgb_to_province.get(&color) {
                Some(p) => p.0,
                None => {
                    return Err(LoadError::UnknownMapColor {
                        x: (i % w) as u32,
                        y: (i / w) as u32,
                        rgb: color,
                    })
                }
            },
        };
        last = Some((color, id));
        grid.push(id);
    }

    world.map_width = width;
    world.map_height = height;
    world.id_grid = grid;
    Ok(())
}

/// `assets_dir` から [`World`] を読み込み・検証する。
pub fn load_from_dir(assets_dir: impl AsRef<Path>) -> Result<World, LoadError> {
    let dir = assets_dir.as_ref();
    let countries: Vec<CountryDef> = read_json(&dir.join(COUNTRIES_FILE))?;
    let states: Vec<StateDef> = read_json(&dir.join(STATES_FILE))?;
    let provinces: ProvincesFile = read_json(&dir.join(PROVINCES_FILE))?;
    let mut world = build_world(countries, states, provinces)?;
    load_id_grid(&mut world, &dir.join(MAP_FILE))?;
    let extra: Vec<AdjacencyEntry> =
        read_optional_json(&dir.join(ADJACENCIES_FILE))?.unwrap_or_default();
    world.adjacency = AdjacencyGraph::build(
        world.provinces.len(),
        world.map_width,
        world.map_height,
        world.wrap_x,
        world.wrap_y,
        &world.id_grid,
        &extra,
    )?;
    world.id_texture_dirty = true;
    world.lookup_dirty = true;
    Ok(world)
}

impl World {
    /// [`load_from_dir`] と同じ。
    pub fn load_from_dir(assets_dir: impl AsRef<Path>) -> Result<World, LoadError> {
        load_from_dir(assets_dir)
    }

    /// Staging 方式のホットリロード。
    ///
    /// 一時 `World` の構築・検証に成功したときのみ `self` と入れ替える。
    /// 現在の `map_mode` と `clock` は引き継ぐ。失敗時は `self` を一切変更しない。
    /// `adjacencies.json` の検証失敗も同様にロールバックされる。
    pub fn reload_from_dir(
        &mut self,
        assets_dir: impl AsRef<Path>,
    ) -> Result<Vec<WorldEvent>, LoadError> {
        let mut staged = load_from_dir(assets_dir)?;
        let mode: MapMode = self.map_mode;
        staged.map_mode = mode;
        staged.clock = self.clock;
        staged.id_texture_dirty = true;
        staged.lookup_dirty = true;
        *self = staged;
        Ok(vec![WorldEvent::WorldReloaded])
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::test_support::*;

    #[test]
    fn loads_sample() {
        let dir = Fixture::default().write();
        let w = load_from_dir(&dir).unwrap();
        assert_eq!(w.countries.len(), 4);
        assert_eq!(w.states.len(), 3);
        assert_eq!(w.provinces.len(), 4);
        assert_eq!(w.states[1].provinces, vec![ProvinceId(1), ProvinceId(2)]);
        assert_eq!(w.states[2].provinces, vec![ProvinceId(3)]);
        assert_eq!(w.provinces[1].controller, CountryId(1)); // 省略 → owner
        assert_eq!(w.provinces[3].controller, CountryId(2));
        assert_eq!((w.map_width, w.map_height), (4, 2));
        assert_eq!(w.id_grid, vec![0, 1, 1, 0, 2, 2, 3, 3]);
        assert!(w.id_texture_dirty && w.lookup_dirty);
        assert_eq!(w.provinces[0].name, "海");
        assert_eq!(w.countries[0].tag, "NONE");
        assert_eq!(w.rgb_to_province[&[1, 1, 1]], ProvinceId(1));
    }

    #[test]
    fn explicit_and_null_controller() {
        let mut f = Fixture::default();
        f.provinces = r#"{"sea_rgb":[0,0,255],"provinces":[
            {"id":1,"name":"P1","rgb":[1,1,1],"state_id":1,"controller":"bbb"},
            {"id":2,"name":"P2","rgb":[2,2,2],"state_id":1,"controller":null},
            {"id":3,"name":"P3","rgb":[3,3,3],"state_id":2}]}"#
            .into();
        let w = load_from_dir(f.write()).unwrap();
        assert_eq!(w.provinces[1].controller, CountryId(2));
        assert_eq!(w.provinces[2].controller, CountryId(1));
    }

    fn expect_err(f: Fixture) -> LoadError {
        load_from_dir(f.write()).unwrap_err()
    }

    #[test]
    fn rejects_bad_countries() {
        let mut f = Fixture::default();
        f.countries = r#"[{"tag":"none","name":"x","color":[1,2,3]}]"#.into();
        assert!(matches!(expect_err(f), LoadError::ReservedCountryTag));
        let mut f = Fixture::default();
        f.countries = r#"[{"tag":"AAA","name":"x","color":[1,2,3]},{"tag":"aaa","name":"y","color":[1,2,3]}]"#.into();
        assert!(matches!(
            expect_err(f),
            LoadError::DuplicateCountryTag { .. }
        ));
    }

    #[test]
    fn rejects_bad_states() {
        let mk = |states: &str| {
            let mut f = Fixture::default();
            f.states = states.into();
            expect_err(f)
        };
        assert!(matches!(
            mk(r#"[{"id":0,"name":"a","owner":"AAA","color":[1,1,1]}]"#),
            LoadError::ZeroStateId
        ));
        assert!(matches!(
            mk(
                r#"[{"id":1,"name":"a","owner":"AAA","color":[1,1,1]},{"id":1,"name":"b","owner":"AAA","color":[1,1,1]}]"#
            ),
            LoadError::DuplicateStateId(1)
        ));
        assert!(matches!(
            mk(
                r#"[{"id":1,"name":"a","owner":"AAA","color":[1,1,1]},{"id":3,"name":"b","owner":"AAA","color":[1,1,1]}]"#
            ),
            LoadError::MissingStateId(2)
        ));
        assert!(matches!(
            mk(r#"[{"id":1,"name":"a","owner":"ZZZ","color":[1,1,1]}]"#),
            LoadError::UnknownStateOwner { state: 1, .. }
        ));
    }

    #[test]
    fn rejects_bad_provinces() {
        let mk = |body: &str| {
            let mut f = Fixture::default();
            f.provinces = format!(r#"{{"sea_rgb":[0,0,255],"provinces":[{body}]}}"#);
            expect_err(f)
        };
        assert!(matches!(
            mk(r#"{"id":0,"name":"a","rgb":[1,1,1],"state_id":1}"#),
            LoadError::ZeroProvinceId
        ));
        assert!(matches!(
            mk(r#"{"id":2,"name":"a","rgb":[1,1,1],"state_id":1}"#),
            LoadError::MissingProvinceId(1)
        ));
        assert!(matches!(
            mk(r#"{"id":1,"name":"a","rgb":[1,1,1],"state_id":9}"#),
            LoadError::UnknownProvinceState {
                province: 1,
                state_id: 9
            }
        ));
        assert!(matches!(
            mk(r#"{"id":1,"name":"a","rgb":[1,1,1],"state_id":0}"#),
            LoadError::UnknownProvinceState { .. }
        ));
        assert!(matches!(
            mk(r#"{"id":1,"name":"a","rgb":[1,1,1],"state_id":1,"controller":"QQQ"}"#),
            LoadError::UnknownProvinceController { .. }
        ));
        assert!(matches!(
            mk(r#"{"id":1,"name":"a","rgb":[0,0,255],"state_id":1}"#),
            LoadError::ProvinceRgbIsSea { .. }
        ));
        assert!(matches!(
            mk(
                r#"{"id":1,"name":"a","rgb":[1,1,1],"state_id":1},{"id":2,"name":"b","rgb":[1,1,1],"state_id":1}"#
            ),
            LoadError::DuplicateProvinceRgb {
                first: 1,
                second: 2,
                ..
            }
        ));
    }

    #[test]
    fn rejects_unknown_map_color_with_coordinates() {
        let mut f = Fixture::default();
        f.pixels[5] = [9, 9, 9]; // (x=1, y=1)
        let err = expect_err(f);
        match &err {
            LoadError::UnknownMapColor { x, y, rgb } => {
                assert_eq!((*x, *y, *rgb), (1, 1, [9, 9, 9]));
            }
            other => panic!("unexpected: {other}"),
        }
        let msg = err.to_string();
        assert!(msg.contains("(1, 1)") && msg.contains("#090909"), "{msg}");
    }

    #[test]
    fn json_error_has_location_and_missing_file() {
        let mut f = Fixture::default();
        f.countries = "[\n  {oops}\n]".into();
        match expect_err(f) {
            LoadError::Json {
                file, line, column, ..
            } => {
                assert!(file.contains("countries.json"));
                assert_eq!(line, 2);
                assert!(column > 0);
            }
            other => panic!("unexpected: {other}"),
        }
        let dir = Fixture::default().write();
        std::fs::remove_file(dir.join(MAP_FILE)).unwrap();
        assert!(matches!(load_from_dir(&dir), Err(LoadError::Io { .. })));
    }

    #[test]
    fn rejects_non_rgb8_png() {
        let dir = Fixture::default().write();
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 255, 255]));
        img.save(dir.join(MAP_FILE)).unwrap();
        assert!(matches!(
            load_from_dir(&dir),
            Err(LoadError::UnsupportedImageFormat { .. })
        ));
    }

    #[test]
    fn bom_is_tolerated() {
        let mut f = Fixture::default();
        f.countries = format!("\u{feff}{}", f.countries);
        assert!(load_from_dir(f.write()).is_ok());
    }

    #[test]
    fn reload_swaps_on_success_and_keeps_self_on_failure() {
        let dir = Fixture::default().write();
        let mut w = load_from_dir(&dir).unwrap();
        w.map_mode = MapMode::State;
        w.id_texture_dirty = false;
        w.lookup_dirty = false;
        w.provinces[1].controller = CountryId(2); // ランタイム変更はリロードで破棄される

        let events = w.reload_from_dir(&dir).unwrap();
        assert_eq!(events, vec![WorldEvent::WorldReloaded]);
        assert_eq!(w.map_mode, MapMode::State);
        assert_eq!(w.provinces[1].controller, CountryId(1));
        assert!(w.id_texture_dirty && w.lookup_dirty);

        // 壊れたデータでのリロードは self を変えない
        std::fs::write(dir.join(STATES_FILE), "[]garbage").unwrap();
        w.provinces[1].controller = CountryId(3);
        w.id_texture_dirty = false;
        w.lookup_dirty = false;
        let before = format!("{w:?}");
        assert!(w.reload_from_dir(&dir).is_err());
        assert_eq!(format!("{w:?}"), before);
    }

    fn nb(w: &World, id: u16) -> Vec<(u16, crate::adjacency::EdgeKind)> {
        w.adjacency
            .neighbors(ProvinceId(id))
            .iter()
            .map(|e| (e.to.0, e.kind))
            .collect()
    }

    #[test]
    fn missing_adjacencies_file_loads_land_only() {
        let dir = Fixture::default().write();
        assert!(!dir.join(ADJACENCIES_FILE).exists());
        let w = load_from_dir(&dir).unwrap();
        use crate::adjacency::EdgeKind::Land;
        assert_eq!(nb(&w, 1), vec![(2, Land), (3, Land)]);
        assert_eq!(nb(&w, 2), vec![(1, Land), (3, Land)]);
        assert_eq!(w.adjacency().centroids.len(), w.provinces.len());
        assert_eq!(w.clock(), &crate::clock::GameClock::default());
    }

    #[test]
    fn adjacencies_file_adds_edges_and_bom_is_tolerated() {
        let dir = Fixture::default().write();
        std::fs::write(
            dir.join(ADJACENCIES_FILE),
            "\u{feff}[{\"from\":1,\"to\":3,\"kind\":\"strait\",\"cost_multiplier\":2.0}]",
        )
        .unwrap();
        let w = load_from_dir(&dir).unwrap();
        use crate::adjacency::EdgeKind::{Land, Strait};
        // 1-3 は陸路でも隣接しているので上書きされる。
        assert_eq!(nb(&w, 1), vec![(2, Land), (3, Strait)]);
        assert_eq!(nb(&w, 3), vec![(1, Strait), (2, Land)]);
    }

    #[test]
    fn rejects_zero_or_unknown_province_id_and_rolls_back_on_reload() {
        let dir = Fixture::default().write();
        let mut w = load_from_dir(&dir).unwrap();
        w.apply_command(crate::command::Command::AdvanceTicks(5), None)
            .unwrap();
        w.apply_command(crate::command::Command::SetPaused(false), None)
            .unwrap();
        let ok_adj = r#"[{"from":1,"to":3,"kind":"canal"}]"#;
        std::fs::write(dir.join(ADJACENCIES_FILE), ok_adj).unwrap();
        w.reload_from_dir(&dir).unwrap();
        assert_eq!(w.clock.tick, 5, "clock is carried over by reload");
        assert!(!w.clock.paused);
        let good_edges = nb(&w, 1);

        let cases = [
            r#"[{"from":0,"to":1,"kind":"strait"}]"#,
            r#"[{"from":1,"to":4,"kind":"strait"}]"#,
            r#"[{"from":1,"to":1,"kind":"strait"}]"#,
            r#"[{"from":1,"to":2,"kind":"strait","cost_multiplier":0}]"#,
            r#"[{"from":1,"to":2,"kind":"strait"},{"from":2,"to":1,"kind":"strait"}]"#,
            r#"[{"from":1,"to":2,"kind":"bridge"}]"#,
            r#"{"not":"an array"}"#,
            "[garbage",
        ];
        for bad in cases {
            std::fs::write(dir.join(ADJACENCIES_FILE), bad).unwrap();
            let before = format!("{w:?}");
            let err = w.reload_from_dir(&dir).unwrap_err();
            assert_eq!(format!("{w:?}"), before, "world must be untouched for {bad}: {err}");
            assert_eq!(nb(&w, 1), good_edges);
            // 起動時ロードも同じエラーで失敗する。
            assert!(load_from_dir(&dir).is_err(), "{bad}");
        }
        assert!(matches!(
            {
                std::fs::write(dir.join(ADJACENCIES_FILE), cases[0]).unwrap();
                load_from_dir(&dir).unwrap_err()
            },
            LoadError::UnknownAdjacencyProvince { from: 0, to: 1 }
        ));
    }
}
