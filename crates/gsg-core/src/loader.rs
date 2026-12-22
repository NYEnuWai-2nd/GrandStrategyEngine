//! `assets/` ディレクトリからの厳格ローダーとホットリロード。
//!
//! 読み込み対象:
//! - `data/realms.json` (互換: 無ければ旧名 `data/countries.json`), `data/states.json`, `data/provinces.json`
//! - `data/adjacencies.json` (任意。無ければ陸路のみ)
//! - `data/scenario.json` (任意。無ければ既定の暦・ラベル・ルール定数)
//! - `data/units.json` (任意。初期ユニット配置。無ければユニットなし)
//! - `data/unit_types.json` / `data/terrains.json` / `data/resources.json` (任意。M4d の部隊の種類・地形・資源。[`crate::catalog`])
//! - `data/modifiers.json` (任意。M5a の修正値と州タグの対応。[`crate::modifiers`])。`provinces.json` の任意 `tags` も M5a
//! - `data/projects.json` (任意。M7d-1 の日数のかかる仕事。[`crate::projects`])
//! - `data/buildings.json` (任意。M7d-2 の施設。[`crate::buildings`])
//! - `map/provinces.png` (8bit RGB PNG。無ければ旧名 `map/japan_provinces.png`)

use std::collections::BTreeMap;
use std::path::Path;

use image::DynamicImage;
use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::adjacency::{AdjacencyEntry, AdjacencyGraph};
use crate::fixed::Fixed;
use crate::scenario::{ScenarioDisplay, ScenarioFile};
use crate::types::{
    LoadError, Province, ProvinceId, ProvinceKind, Realm, RealmId, State, StateId, WorldEvent,
};
use crate::world::World;

pub const REALMS_FILE: &str = "data/realms.json";
/// `realms.json` の旧名。`realms.json` が無いときだけ読む (非推奨)。
pub const LEGACY_COUNTRIES_FILE: &str = "data/countries.json";
pub const STATES_FILE: &str = "data/states.json";
pub const PROVINCES_FILE: &str = "data/provinces.json";
pub const ADJACENCIES_FILE: &str = "data/adjacencies.json";
/// 任意のシナリオ定義 (暦・開始日時・UI ラベル)。無ければ既定値。
pub const SCENARIO_FILE: &str = "data/scenario.json";
/// 任意の初期ユニット配置 `[{ "owner": "EJP", "province": 12, "strength": 80 }, ...]` (`strength` は任意)。
pub const UNITS_FILE: &str = "data/units.json";
/// 地図の画像の旧名 (M4d より前のアセット。`map/provinces.png` が無いときだけ読む)。
pub const MAP_FILE: &str = "map/japan_provinces.png";
/// 地図の画像 (M4d。日本以外のシナリオでも使える名前)。
pub const GENERIC_MAP_FILE: &str = "map/provinces.png";

/// 地図の画像のパス (`map/provinces.png` があればそれ、無ければ旧名)。
pub fn map_file_path(dir: &Path) -> std::path::PathBuf {
    let generic = dir.join(GENERIC_MAP_FILE);
    if crate::vfs::is_file(&generic) {
        generic
    } else {
        dir.join(MAP_FILE)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UnitDef {
    owner: String,
    province: u16,
    /// 初期兵力 (任意。省略時は `rules.unit_max_strength`。0 以下・上限超過はロードエラー)。
    #[serde(default)]
    strength: Option<crate::fixed::Fixed>,
    /// M4d: 部隊の種類の id (省略時は先頭の種類)。
    #[serde(default, rename = "type")]
    unit_type: Option<String>,
}

/// `units.json` (任意) を読み、検証して `world.initial_units` と `world.units` を設定する。
///
/// `owner` は realms.json と同じ tag 解決規則 (大文字小文字を区別しない。`NONE` は不可)。
/// 陸地以外・未定義プロヴィンス・未定義 Realm はロードエラー。ロード順に `UnitId(1)` から採番する。
fn load_units(world: &mut World, dir: &Path) -> Result<(), LoadError> {
    let Some(defs) = read_optional_json::<Vec<UnitDef>>(&dir.join(UNITS_FILE))? else {
        world.initial_units = None;
        return Ok(());
    };
    let mut initial = Vec::with_capacity(defs.len());
    for (index, def) in defs.into_iter().enumerate() {
        let owner = world
            .realm_by_tag(&def.owner)
            .filter(|id| id.0 != 0)
            .ok_or_else(|| LoadError::UnknownUnitOwner {
                index,
                tag: def.owner.clone(),
            })?;
        let province = ProvinceId(def.province);
        let kind = match world.province(province) {
            Some(p) if province.0 != 0 => p.kind,
            _ => {
                return Err(LoadError::UnknownUnitProvince {
                    index,
                    province: def.province,
                })
            }
        };
        if kind != ProvinceKind::Land {
            return Err(LoadError::NonLandUnitProvince {
                index,
                province: def.province,
                kind,
            });
        }
        let unit_type = match &def.unit_type {
            None => crate::catalog::UnitTypeId(0),
            Some(t) => world.catalog.unit_type_by_id(t).ok_or_else(|| LoadError::Catalog {
                file: UNITS_FILE.to_string(),
                reason: format!("{index} 番目の type `{t}` は unit_types.json にありません"),
            })?,
        };
        let max = world.catalog.unit_type(unit_type).max_strength;
        if let Some(value) = def.strength {
            if value <= crate::fixed::Fixed::ZERO || value > max {
                return Err(LoadError::InvalidUnitStrength { index, value, max });
            }
        }
        initial.push(crate::world::InitialUnit {
            owner,
            province,
            strength: def.strength,
            unit_type,
        });
    }
    for unit in &initial {
        world
            .push_unit_of(unit.owner, unit.province, unit.strength, unit.unit_type)
            .map_err(|_| LoadError::TooManyEntries {
                kind: "units",
                count: initial.len(),
            })?;
    }
    world.initial_units = Some(initial);
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RealmDef {
    tag: String,
    name: String,
    color: [u8; 3],
    /// 宗主のタグ (省略 / `null` = 独立)。`countries.json` 形式にはこの項目が無い。
    #[serde(default)]
    parent: Option<String>,
    /// M4a: 資源の初期値 (省略時は `rules.initial_stockpile`)。指定すると資源の仕組みが有効になる。
    /// M4d: 数値なら既定の資源、オブジェクトなら資源の id ごと。
    #[serde(default)]
    stockpile: Option<crate::catalog::AmountDef>,
    /// M4a Step 4: 開始時に AI が担当するか (省略 = `false`)。
    #[serde(default)]
    ai: bool,
    /// M4b-1: AI プロファイル名 (`scenario.json` の `ai_profiles` のキー。省略 = `rules.ai_*` のまま)。
    #[serde(default)]
    ai_profile: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateDef {
    id: u16,
    name: String,
    owner: String,
    color: [u8; 3],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProvincesFile {
    sea_rgb: [u8; 3],
    #[serde(default)]
    wrap_x: bool,
    #[serde(default)]
    wrap_y: bool,
    provinces: Vec<ProvinceDef>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProvinceDef {
    id: u16,
    name: String,
    rgb: [u8; 3],
    #[serde(default)]
    kind: ProvinceKind,
    #[serde(default)]
    state_id: Option<u16>,
    #[serde(default)]
    controller: Option<String>,
    /// M4d: 地形の id (`terrains.json`)。
    #[serde(default)]
    terrain: Option<String>,
    /// M4d: この土地を直接支配する Realm が毎日得る資源 (資源の id → 量)。
    #[serde(default)]
    production: Option<BTreeMap<String, Fixed>>,
    /// M5a: 州タグ (`capital` など。意味は `modifiers.json` の `province_tags` と式で決める)。
    #[serde(default)]
    tags: Vec<String>,
    /// M5a Step 4: 勝利点 (0..=`MAX_VICTORY_POINTS`。省略時は 0)。
    #[serde(default)]
    victory_points: Option<u32>,
}

/// M4d: [`crate::catalog::Catalog::load`] 用 (ファイルが無ければ `None`)。
pub(crate) fn read_optional_json_pub<T: DeserializeOwned>(
    path: &Path,
) -> Result<Option<T>, LoadError> {
    read_optional_json(path)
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
    let text = crate::vfs::read_to_string(path).map_err(|source| LoadError::Io {
        file: file.clone(),
        source,
    })?;
    parse_json(file, &text)
}

/// ファイルが存在しない (`NotFound`) ときのみ `None`。それ以外の IO・JSON エラーは `Err`。
fn read_optional_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, LoadError> {
    let file = path.display().to_string();
    let text = match crate::vfs::read_to_string(path) {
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

/// `parent` タグを解決し、未定義・自己参照・循環を `LoadError` にする。
fn resolve_realm_parents(
    world: &mut World,
    parent_tags: Vec<(RealmId, String)>,
) -> Result<(), LoadError> {
    for (id, parent_tag) in parent_tags {
        let tag = world.realms[usize::from(id.0)].tag.clone();
        // `NONE` (無所属) は宗主にできない。
        let parent = world
            .realm_by_tag(&parent_tag)
            .filter(|p| p.0 != 0)
            .ok_or_else(|| LoadError::UnknownRealmParent {
                tag: tag.clone(),
                parent: parent_tag.clone(),
            })?;
        if parent == id {
            return Err(LoadError::SelfParent { tag });
        }
        world.realms[usize::from(id.0)].parent = Some(parent);
    }

    // 循環検出 (0 = 未訪問 / 1 = 探索中 / 2 = 完了)。
    let mut mark = vec![0u8; world.realms.len()];
    for start in 1..world.realms.len() {
        let mut path: Vec<usize> = Vec::new();
        let mut cur = start;
        let mut closed_loop = false;
        loop {
            match mark[cur] {
                0 => {}
                // 探索中 (= 今回の経路上) の Realm に戻ってきた。
                1 => {
                    closed_loop = true;
                    break;
                }
                // 検証済みの経路に合流した。
                _ => break,
            }
            mark[cur] = 1;
            path.push(cur);
            match world.realms[cur].parent {
                Some(p) => cur = usize::from(p.0),
                None => break,
            }
        }
        if closed_loop {
            // `cur` から経路を一周している = 循環。
            let from = path.iter().position(|&i| i == cur).unwrap_or(0);
            let mut names: Vec<&str> = path[from..]
                .iter()
                .map(|&i| world.realms[i].tag.as_str())
                .collect();
            names.push(world.realms[cur].tag.as_str());
            return Err(LoadError::RealmParentCycle {
                cycle: names.join(" -> "),
            });
        }
        for i in path {
            mark[i] = 2;
        }
    }
    Ok(())
}

/// JSON 3 種から(画像なしの)ワールドを構築・検証する。
fn build_world(
    realm_defs: Vec<RealmDef>,
    state_defs: Vec<StateDef>,
    provinces_file: ProvincesFile,
    catalog: crate::catalog::Catalog,
) -> Result<World, LoadError> {
    let sea_rgb = provinces_file.sea_rgb;
    let mut world = World::empty(sea_rgb);
    world.catalog = catalog;
    let n_extra = world.catalog.resources.len() - 1;
    world.initial_extra_stockpiles = vec![vec![None; n_extra]];
    world.wrap_x = provinces_file.wrap_x;
    world.wrap_y = provinces_file.wrap_y;

    // --- realms ---
    check_count("realms", realm_defs.len())?;
    // parent は他の Realm より後ろで定義されていてもよいので、タグを全部登録した後で解決する。
    let mut parent_tags: Vec<(RealmId, String)> = Vec::new();
    for (index, def) in realm_defs.into_iter().enumerate() {
        let tag = def.tag.trim().to_uppercase();
        if tag.is_empty() {
            return Err(LoadError::EmptyRealmTag { index });
        }
        if tag == "NONE" {
            return Err(LoadError::ReservedRealmTag);
        }
        let id = RealmId(world.realms.len() as u16);
        if world.tag_to_realm.insert(tag.clone(), id).is_some() {
            return Err(LoadError::DuplicateRealmTag { tag });
        }
        if let Some(parent) = def.parent {
            parent_tags.push((id, parent));
        }
        let (main, extra) = match def.stockpile {
            None => (None, vec![None; n_extra]),
            Some(crate::catalog::AmountDef::Main(v)) => (Some(v), vec![None; n_extra]),
            Some(crate::catalog::AmountDef::PerResource(map)) => {
                let mut main = None;
                let mut extra = vec![None; n_extra];
                for (rid, v) in map {
                    match world.catalog.resource_by_id(&rid) {
                        Some(r) if r.0 == 0 => main = Some(v),
                        Some(r) => extra[usize::from(r.0) - 1] = Some(v),
                        None => {
                            return Err(LoadError::Catalog {
                                file: REALMS_FILE.to_string(),
                                reason: format!("`{tag}` の stockpile の資源 `{rid}` は resources.json にありません"),
                            })
                        }
                    }
                }
                (main, extra)
            }
        };
        world.initial_stockpiles.push(main);
        world.initial_extra_stockpiles.push(extra);
        world.initial_ai.push(def.ai);
        world.realm_ai_profiles.push(def.ai_profile);
        world.realms.push(Realm {
            id,
            tag,
            name: def.name,
            color: def.color,
            parent: None,
        });
    }
    resolve_realm_parents(&mut world, parent_tags)?;

    // --- states ---
    check_count("states", state_defs.len())?;
    for def in order_by_id(IdKind::State, state_defs, |d| d.id)? {
        let owner =
            world
                .realm_by_tag(&def.owner)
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
    // M5a: 州タグ (海域 ID 0 の分は空)。
    let mut raw_tags: Vec<Vec<String>> = vec![Vec::new()];
    for def in order_by_id(IdKind::Province, provinces_file.provinces, |d| d.id)? {
        let state_id = match (def.kind, def.state_id) {
            (ProvinceKind::Land, None) => {
                return Err(LoadError::MissingProvinceState { province: def.id });
            }
            (ProvinceKind::Sea | ProvinceKind::Lake, Some(_)) => {
                return Err(LoadError::UnexpectedProvinceState {
                    province: def.id,
                    kind: def.kind,
                });
            }
            (ProvinceKind::Sea | ProvinceKind::Lake, None) => None,
            (ProvinceKind::Land | ProvinceKind::Impassable, Some(sid)) => {
                let state_idx = usize::from(sid);
                if sid == 0 || state_idx >= world.states.len() {
                    return Err(LoadError::UnknownProvinceState {
                        province: def.id,
                        state_id: sid,
                    });
                }
                Some(StateId(sid))
            }
            (ProvinceKind::Impassable, None) => None,
        };
        let controller = match (def.kind, &def.controller) {
            (ProvinceKind::Land, Some(tag)) => Some(world.realm_by_tag(tag).ok_or_else(|| {
                LoadError::UnknownProvinceController {
                    province: def.id,
                    tag: tag.clone(),
                }
            })?),
            (ProvinceKind::Land, None) => {
                let sid = state_id.expect("land province must have state_id");
                Some(world.states[usize::from(sid.0)].owner)
            }
            (_, Some(_)) => {
                return Err(LoadError::UnexpectedProvinceController {
                    province: def.id,
                    kind: def.kind,
                });
            }
            (_, None) => None,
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
        if let Some(sid) = state_id {
            world.states[usize::from(sid.0)].provinces.push(id);
        }
        let terrain = match &def.terrain {
            None => None,
            Some(t) => Some(world.catalog.terrain_by_id(t).ok_or_else(|| LoadError::Catalog {
                file: PROVINCES_FILE.to_string(),
                reason: format!("プロヴィンス {} の terrain `{t}` は terrains.json にありません", def.id),
            })?),
        };
        let mut production = Vec::new();
        for (rid, v) in def.production.iter().flatten() {
            let r = world.catalog.resource_by_id(rid).ok_or_else(|| LoadError::Catalog {
                file: PROVINCES_FILE.to_string(),
                reason: format!("プロヴィンス {} の production の資源 `{rid}` は resources.json にありません", def.id),
            })?;
            if *v < Fixed::ZERO {
                return Err(LoadError::Catalog {
                    file: PROVINCES_FILE.to_string(),
                    reason: format!("プロヴィンス {} の production は 0 以上にしてください", def.id),
                });
            }
            if *v > Fixed::ZERO {
                production.push((r, *v));
            }
        }
        if def.tags.len() > crate::modifiers::MAX_PROVINCE_TAGS {
            return Err(LoadError::Catalog {
                file: PROVINCES_FILE.to_string(),
                reason: format!(
                    "プロヴィンス {} の tags は {} 個までです",
                    def.id,
                    crate::modifiers::MAX_PROVINCE_TAGS
                ),
            });
        }
        for t in &def.tags {
            if !crate::catalog::is_valid_id(t) {
                return Err(LoadError::Catalog {
                    file: PROVINCES_FILE.to_string(),
                    reason: format!(
                        "プロヴィンス {} の tag `{t}` は英小文字で始まり英小文字・数字・_ だけの 32 文字以内にしてください",
                        def.id
                    ),
                });
            }
        }
        let vp = def.victory_points.unwrap_or(0);
        if vp > crate::capitals::MAX_VICTORY_POINTS {
            return Err(LoadError::Catalog {
                file: PROVINCES_FILE.to_string(),
                reason: format!(
                    "プロヴィンス {} の victory_points は 0..={} です",
                    def.id,
                    crate::capitals::MAX_VICTORY_POINTS
                ),
            });
        }
        world.province_vp.push(vp);
        raw_tags.push(def.tags);
        world.province_terrain.push(terrain);
        world.province_production.push(production);
        world.provinces.push(Province {
            id,
            name: def.name,
            rgb: def.rgb,
            kind: def.kind,
            state_id,
            controller,
        });
    }
    install_province_tags(&mut world, raw_tags);
    Ok(world)
}

/// M5a: 州タグの名前の表 (UTF-8 バイト順) と、各州のタグの添字 (昇順・重複なし) を作る。
fn install_province_tags(world: &mut World, raw: Vec<Vec<String>>) {
    let names: std::collections::BTreeSet<&String> = raw.iter().flatten().collect();
    let names: Vec<String> = names.into_iter().cloned().collect();
    world.province_tags = raw
        .iter()
        .map(|tags| {
            let mut ids: Vec<u16> = tags
                .iter()
                .filter_map(|t| names.binary_search(t).ok().map(|i| i as u16))
                .collect();
            ids.sort_unstable();
            ids.dedup();
            ids
        })
        .collect();
    world.tag_names = names;
}

fn load_modifiers(world: &mut World, dir: &Path) -> Result<(), LoadError> {
    let path = dir.join(crate::modifiers::MODIFIERS_FILE);
    let Some(file) = read_optional_json::<crate::modifiers::ModifiersFile>(&path)? else {
        return Ok(());
    };
    let data = crate::modifiers::compile(world, &file).map_err(|errors| LoadError::Script {
        file: path.display().to_string(),
        errors,
    })?;
    world.modifiers = std::sync::Arc::new(data);
    Ok(())
}

/// PNG を読み、全ピクセルを走査して `id_grid` を構築する。
fn load_id_grid(world: &mut World, path: &Path) -> Result<(), LoadError> {
    let file = path.display().to_string();
    // wasm32 ではファイルシステムが無いので、メモリ上のファイルから読む (ネイティブは従来どおり)。
    #[cfg(not(target_arch = "wasm32"))]
    let opened = image::open(path);
    #[cfg(target_arch = "wasm32")]
    let opened = crate::vfs::read(path)
        .map_err(image::ImageError::IoError)
        .and_then(|bytes| image::load_from_memory_with_format(&bytes, image::ImageFormat::Png));
    let img = match opened {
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

/// `realms.json` を読む。無ければ旧名 `countries.json` を (警告付きで) 読む。
///
/// どちらも無いときは `realms.json` の読み込みエラーを返す。`realms.json` が在って壊れているときは
/// `countries.json` へはフォールバックせずそのエラーを返す。
fn read_realm_defs(dir: &Path, warnings: &mut Vec<String>) -> Result<Vec<RealmDef>, LoadError> {
    if let Some(defs) = read_optional_json(&dir.join(REALMS_FILE))? {
        return Ok(defs);
    }
    match read_optional_json(&dir.join(LEGACY_COUNTRIES_FILE))? {
        Some(defs) => {
            warnings.push(format!(
                "{LEGACY_COUNTRIES_FILE} は非推奨です。{REALMS_FILE} に改名してください / deprecated: rename to {REALMS_FILE}"
            ));
            Ok(defs)
        }
        None => read_json(&dir.join(REALMS_FILE)),
    }
}

/// `realms.json` の `stockpile` の値域 (0 以上、`rules.max_stockpile` 以下)。
fn check_realm_stockpiles(world: &World) -> Result<(), LoadError> {
    let max = world.catalog.resources[0].max;
    for (realm, extra) in world.realms.iter().zip(&world.initial_extra_stockpiles) {
        for (i, v) in extra.iter().enumerate() {
            let Some(v) = *v else { continue };
            let res = &world.catalog.resources[i + 1];
            if v < Fixed::ZERO || res.max.is_some_and(|m| v > m) {
                return Err(LoadError::Catalog {
                    file: REALMS_FILE.to_string(),
                    reason: format!("`{}` の stockpile.{} は 0 以上・max 以下にしてください", realm.tag, res.id),
                });
            }
        }
    }
    for (realm, value) in world.realms.iter().zip(&world.initial_stockpiles) {
        let Some(value) = *value else {
            continue;
        };
        let expected = if value < Fixed::ZERO {
            "0 以上 / must be >= 0"
        } else if max.is_some_and(|m| value > m) {
            "rules.max_stockpile 以下 / must be <= rules.max_stockpile"
        } else {
            continue;
        };
        return Err(LoadError::InvalidRealmStockpile {
            tag: realm.tag.clone(),
            value,
            expected,
        });
    }
    Ok(())
}

/// M4b-1: `variables.json` (任意) を読み、変数スキーマと式を検証して `world` に入れる。
/// `realms.json` の `ai_profile` が `scenario.json` の `ai_profiles` にあるか。
fn check_realm_ai_profiles(world: &World) -> Result<(), LoadError> {
    for (realm, profile) in world.realms.iter().zip(&world.realm_ai_profiles) {
        if let Some(name) = profile {
            if !world.scenario.ai_profiles.contains_key(name) {
                return Err(LoadError::UnknownAiProfile {
                    tag: realm.tag.clone(),
                    profile: name.clone(),
                });
            }
        }
    }
    Ok(())
}

/// 数値を読む初期値は、評価せずに返す ([`crate::script::install`])。
fn load_variables(world: &mut World, dir: &Path) -> Result<Vec<crate::script::DeferredInitial>, LoadError> {
    let path = dir.join(crate::script::VARIABLES_FILE);
    let Some(file) = read_optional_json::<crate::script::VariablesFile>(&path)? else {
        return Ok(Vec::new());
    };
    crate::script::install(world, file).map_err(|errors| LoadError::Script {
        file: path.display().to_string(),
        errors,
    })
}

fn load_scripted(world: &mut World, dir: &Path) -> Result<(), LoadError> {
    let path = dir.join(crate::scripted::EVENTS_FILE);
    let Some(file) = read_optional_json::<crate::scripted::EventsFile>(&path)? else {
        return Ok(());
    };
    let data = crate::scripted::compile(world, &file).map_err(|errors| LoadError::Script {
        file: path.display().to_string(),
        errors,
    })?;
    world.scripted = std::sync::Arc::new(data);
    Ok(())
}

/// M7d-1: `projects.json` の式と効果を型付けする (`events.json` の後)。
fn compile_projects(world: &mut World, dir: &Path, file: &crate::projects::ProjectsFile) -> Result<(), LoadError> {
    let data = crate::projects::compile(world, file).map_err(|errors| LoadError::Script {
        file: dir.join(crate::projects::PROJECTS_FILE).display().to_string(),
        errors,
    })?;
    world.projects = std::sync::Arc::new(data);
    Ok(())
}

/// `dir` の `scenario.json` から表示名・バージョン・区分だけを読む。地図などはロードしない。
///
/// 選んでいないシナリオの名前を一覧に出すために使う。`scenario.json` か `display` が無ければ `None`。
pub fn load_scenario_display(dir: impl AsRef<Path>) -> Result<Option<ScenarioDisplay>, LoadError> {
    match read_optional_json::<ScenarioFile>(&dir.as_ref().join(SCENARIO_FILE))? {
        Some(file) => file.into_display(),
        None => Ok(None),
    }
}

/// `assets_dir` から [`World`] を読み込み・検証する。
pub fn load_from_dir(assets_dir: impl AsRef<Path>) -> Result<World, LoadError> {
    load_from_dir_with_warnings(assets_dir).map(|(world, _warnings)| world)
}

/// [`load_from_dir`] と同じだが、非推奨形式の使用などの警告文も返す (呼び出し側がログに出す)。
pub fn load_from_dir_with_warnings(
    assets_dir: impl AsRef<Path>,
) -> Result<(World, Vec<String>), LoadError> {
    let dir = assets_dir.as_ref();
    let mut warnings = Vec::new();
    let realms = read_realm_defs(dir, &mut warnings)?;
    // scenario.json は任意。realm 定義の直後に読み、不正な暦はここで失敗させる
    // (staging reload なら直前の World がそのまま残る)。
    let scenario = read_optional_json::<ScenarioFile>(&dir.join(SCENARIO_FILE))?
        .unwrap_or_default()
        .into_scenario()?;
    let catalog = crate::catalog::Catalog::load(dir, &scenario.rules, Some(&scenario.labels.resource))?;
    let states: Vec<StateDef> = read_json(&dir.join(STATES_FILE))?;
    let provinces: ProvincesFile = read_json(&dir.join(PROVINCES_FILE))?;
    let mut world = build_world(realms, states, provinces, catalog)?;
    world.clock = scenario.new_clock();
    world.reseed(scenario.seed);
    world.scenario = scenario;
    check_realm_stockpiles(&world)?;
    check_realm_ai_profiles(&world)?;
    crate::ai_profile::check_profile_tags(&world.scenario.ai_profiles, &world.tag_names)?;
    // M5a Step 4: 本来の首都と臨時首都 (州タグと所有・支配の後)。
    crate::capitals::install(&mut world)?;
    world.init_stockpiles();
    world.init_ai();
    load_units(&mut world, dir)?;
    // M5a: 修正値 (州タグの後、events.json の前)。
    load_modifiers(&mut world, dir)?;
    // M7d-2: 施設と開始時のレベル (効果を修正値の列に足すので、modifiers.json の後)。
    let buildings_path = dir.join(crate::buildings::BUILDINGS_FILE);
    let buildings_error = |errors| LoadError::Script {
        file: buildings_path.display().to_string(),
        errors,
    };
    if let Some(file) = read_optional_json::<crate::buildings::BuildingsFile>(&buildings_path)? {
        crate::buildings::install(&mut world, &file).map_err(buildings_error)?;
    }
    // M7d-1: プロジェクトは、id だけを先に式へ渡し、型付けは events.json の後にする。
    let projects = read_optional_json::<crate::projects::ProjectsFile>(&dir.join(crate::projects::PROJECTS_FILE))?;
    // M4d: 式から `realm.resource.<id>` を引けるように、資源の id を写しておく (install より前)。
    // M5a: 同じく `province.tag.<tag>` と `realm.has_modifier.<id>` の名前も写す。
    {
        let script = std::sync::Arc::make_mut(&mut world.script);
        script.resource_ids = world.catalog.resources.iter().skip(1).map(|r| r.id.clone()).collect();
        script.tag_ids = world.tag_names.clone();
        script.modifier_ids = world.modifiers.named().iter().map(|m| m.id.clone()).collect();
        script.modifier_scopes = world.modifiers.named().iter().map(|m| m.scope).collect();
        script.stat_ids = world.modifiers.stats.iter().map(|s| (s.scope, s.id.clone())).collect();
        script.building_ids = world.buildings.buildings().iter().map(|b| (b.scope, b.id.clone())).collect();
        script.project_ids = projects.as_ref().map(crate::projects::sorted_ids).unwrap_or_default();
    }
    let deferred = load_variables(&mut world, dir)?;
    // M7c-2: 数値と修正値の式の型付けと、循環の検査 (変数の後、events.json の前)。
    // M7d-2: 施設の効果の式も同じ検査に入れる。
    if world.modifiers.is_present() || world.buildings.present {
        crate::stats::link(&mut world).map_err(|errors| {
            // どのファイルの式かは、誤りの文の頭 (`modifier`・`stat`・`building`) で分かる。
            let modifiers = world.modifiers.is_present() && errors.iter().any(|e| !e.starts_with("building `"));
            let file = if modifiers { crate::modifiers::MODIFIERS_FILE } else { crate::buildings::BUILDINGS_FILE };
            LoadError::Script {
                file: dir.join(file).display().to_string(),
                errors,
            }
        })?;
    }
    if world.buildings.present {
        crate::buildings::link(&mut world).map_err(buildings_error)?;
    }
    crate::script::install_deferred(&mut world, deferred).map_err(|errors| LoadError::Script {
        file: dir.join(crate::script::VARIABLES_FILE).display().to_string(),
        errors,
    })?;
    // M5b Step 2: 講和の重みの厭戦の式 (変数の後)。
    crate::peace::compile_weariness(&mut world)?;
    load_scripted(&mut world, dir)?;
    if let Some(file) = &projects {
        compile_projects(&mut world, dir, file)?;
    }
    load_id_grid(&mut world, &map_file_path(dir))?;
    let extra: Vec<AdjacencyEntry> =
        read_optional_json(&dir.join(ADJACENCIES_FILE))?.unwrap_or_default();
    let kinds: Vec<ProvinceKind> = world.provinces.iter().map(|p| p.kind).collect();
    world.adjacency = AdjacencyGraph::build_with_kinds(
        &kinds,
        world.map_width,
        world.map_height,
        world.wrap_x,
        world.wrap_y,
        &world.id_grid,
        &extra,
        &mut warnings,
    )?;
    if world.province_terrain.iter().flatten().next().is_some() {
        let mult: Vec<Option<Fixed>> = world
            .province_terrain
            .iter()
            .map(|t| t.and_then(|t| world.catalog.terrain(t)).map(|t| t.move_cost))
            .collect();
        world.adjacency.apply_target_cost_multipliers(&mult);
    }
    world.id_texture_dirty = true;
    world.lookup_dirty = true;
    world.asset_data_hash = Some(world.data_hash());
    // M7c-2: 数値と条件の最初の評価 (失敗は診断に残る)。`on_startup` が変数を変えうるので、その後にも評価する。
    world.evaluate_held(&mut Vec::new());
    // M7d-2: 施設の開始時のレベルが、枠と最大レベルに収まっているか (枠の式は変数と数値を読む)。
    if world.buildings.present {
        crate::buildings::check_initial(&world).map_err(buildings_error)?;
    }
    // M5a: `on_startup` (アセットの data_hash を控えた後。失敗は診断に残る)。
    world.run_startup_on_actions();
    if world.scripted.has_on_action(crate::scripted::OnAction::Startup) {
        world.evaluate_held(&mut Vec::new());
    }
    Ok((world, warnings))
}

impl World {
    /// [`load_from_dir`] と同じ。
    pub fn load_from_dir(assets_dir: impl AsRef<Path>) -> Result<World, LoadError> {
        load_from_dir(assets_dir)
    }

    /// Staging 方式のホットリロード。
    ///
    /// 一時 `World` の構築・検証に成功したときのみ `self` と入れ替える。
    /// `tick` と PRNG 状態だけを引き継ぎ、暦・開始日時・tick_unit・seed は新しい `scenario.json` のものを使う
    /// (seed は次回のロード・`reseed` から効く)。
    /// ユニット・戦争状態は占領状態 (`controller`) と同様に新しいデータの初期状態 (`units.json`・戦争なし) に戻る。
    /// マップモード等の表示状態は `World` が持たないので対象外。
    /// 失敗時は `self` を一切変更しない。
    /// `adjacencies.json` / `scenario.json` の検証失敗も同様にロールバックされる。
    pub fn reload_from_dir(
        &mut self,
        assets_dir: impl AsRef<Path>,
    ) -> Result<Vec<WorldEvent>, LoadError> {
        self.reload_from_dir_with_warnings(assets_dir)
            .map(|(events, _warnings)| events)
    }

    /// [`World::reload_from_dir`] と同じだが、ロード時の警告文も返す。
    pub fn reload_from_dir_with_warnings(
        &mut self,
        assets_dir: impl AsRef<Path>,
    ) -> Result<(Vec<WorldEvent>, Vec<String>), LoadError> {
        let (mut staged, warnings) = load_from_dir_with_warnings(assets_dir)?;
        staged.clock.tick = self.clock.tick;
        // PRNG 状態も tick と同様に引き継ぐ (新しい scenario.seed では初期化し直さない)。
        *staged.rng_mut() = self.rng().clone();
        staged.id_texture_dirty = true;
        staged.lookup_dirty = true;
        staged.ai_trace = self.ai_trace.take();
        *self = staged;
        Ok((vec![WorldEvent::WorldReloaded], warnings))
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
        assert_eq!(w.realms.len(), 4);
        assert_eq!(w.states.len(), 3);
        assert_eq!(w.provinces.len(), 4);
        assert_eq!(w.states[1].provinces, vec![ProvinceId(1), ProvinceId(2)]);
        assert_eq!(w.states[2].provinces, vec![ProvinceId(3)]);
        assert_eq!(w.provinces[1].kind, ProvinceKind::Land);
        assert_eq!(w.provinces[1].state_id, Some(StateId(1)));
        assert_eq!(w.provinces[1].controller, Some(RealmId(1))); // 省略 → owner
        assert_eq!(w.provinces[3].controller, Some(RealmId(2)));
        assert_eq!((w.map_width, w.map_height), (4, 2));
        assert_eq!(w.id_grid, vec![0, 1, 1, 0, 2, 2, 3, 3]);
        assert!(w.id_texture_dirty && w.lookup_dirty);
        assert_eq!(w.provinces[0].name, "海");
        assert_eq!(w.provinces[0].kind, ProvinceKind::Sea);
        assert_eq!(w.provinces[0].state_id, None);
        assert_eq!(w.provinces[0].controller, None);
        assert_eq!(w.realms[0].tag, "NONE");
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
        assert_eq!(w.provinces[1].controller, Some(RealmId(2)));
        assert_eq!(w.provinces[2].controller, Some(RealmId(1)));
    }

    fn expect_err(f: Fixture) -> LoadError {
        load_from_dir(f.write()).unwrap_err()
    }

    #[test]
    fn rejects_bad_realms() {
        let mut f = Fixture::default();
        f.realms = r#"[{"tag":"none","name":"x","color":[1,2,3]}]"#.into();
        assert!(matches!(expect_err(f), LoadError::ReservedRealmTag));
        let mut f = Fixture::default();
        f.realms = r#"[{"tag":"AAA","name":"x","color":[1,2,3]},{"tag":"aaa","name":"y","color":[1,2,3]}]"#.into();
        assert!(matches!(
            expect_err(f),
            LoadError::DuplicateRealmTag { .. }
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
        f.realms = "[\n  {oops}\n]".into();
        match expect_err(f) {
            LoadError::Json {
                file, line, column, ..
            } => {
                assert!(file.contains("realms.json"));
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
        f.realms = format!("\u{feff}{}", f.realms);
        assert!(load_from_dir(f.write()).is_ok());
    }

    #[test]
    fn reload_swaps_on_success_and_keeps_self_on_failure() {
        let dir = Fixture::default().write();
        let mut w = load_from_dir(&dir).unwrap();
        w.step_n(7).unwrap();
        w.id_texture_dirty = false;
        w.lookup_dirty = false;
        w.provinces[1].controller = Some(RealmId(2)); // ランタイム変更はリロードで破棄される

        let events = w.reload_from_dir(&dir).unwrap();
        assert_eq!(events, vec![WorldEvent::WorldReloaded]);
        assert_eq!(w.clock.tick, 7, "tick は reload で引き継がれる");
        assert_eq!(w.provinces[1].controller, Some(RealmId(1)));
        assert!(w.id_texture_dirty && w.lookup_dirty);

        // 壊れたデータでのリロードは self を変えない
        std::fs::write(dir.join(STATES_FILE), "[]garbage").unwrap();
        w.provinces[1].controller = Some(RealmId(3));
        w.id_texture_dirty = false;
        w.lookup_dirty = false;
        let before = format!("{w:?}");
        assert!(w.reload_from_dir(&dir).is_err());
        assert_eq!(format!("{w:?}"), before);
    }

    // ---- Realm ツリー (Milestone 2.5 Step 2) ----

    fn fixture_with_realms(json: &str) -> Fixture {
        Fixture {
            realms: json.into(),
            ..Fixture::default()
        }
    }

    #[test]
    fn loads_parents_in_any_order_including_forward_references_and_null() {
        let w = load_from_dir(
            fixture_with_realms(
                r#"[{"tag":"AAA","name":"a","color":[1,1,1],"parent":"ccc"},
                    {"tag":"BBB","name":"b","color":[2,2,2],"parent":null},
                    {"tag":"CCC","name":"c","color":[3,3,3]}]"#,
            )
            .write(),
        )
        .unwrap();
        assert_eq!(w.realms[1].parent, Some(RealmId(3)), "後ろで定義された親も参照できる");
        assert_eq!(w.realms[2].parent, None);
        assert_eq!(w.realms[3].parent, None);
        assert_eq!(w.realms[0].parent, None);
        assert_eq!(w.top_realm(RealmId(1)), RealmId(3));
    }

    #[test]
    fn shared_parent_and_chains_are_not_mistaken_for_cycles() {
        // 菱形ではなく「同じ親を持つ兄弟」と「長い鎖」。いずれも循環ではない。
        let w = load_from_dir(
            fixture_with_realms(
                r#"[{"tag":"AAA","name":"a","color":[1,1,1]},
                    {"tag":"BBB","name":"b","color":[2,2,2],"parent":"AAA"},
                    {"tag":"CCC","name":"c","color":[3,3,3],"parent":"AAA"},
                    {"tag":"DDD","name":"d","color":[4,4,4],"parent":"CCC"},
                    {"tag":"EEE","name":"e","color":[5,5,5],"parent":"DDD"}]"#,
            )
            .write(),
        )
        .unwrap();
        assert_eq!(w.top_realm(RealmId(5)), RealmId(1));
        assert_eq!(w.top_realm(RealmId(2)), RealmId(1));
    }

    #[test]
    fn rejects_unknown_self_and_cyclic_parents() {
        let mk = |body: &str| expect_err(fixture_with_realms(&format!("[{body}]")));
        let r = |tag: &str, parent: &str| {
            format!(r#"{{"tag":"{tag}","name":"x","color":[1,2,3],"parent":"{parent}"}}"#)
        };
        let plain = |tag: &str| format!(r#"{{"tag":"{tag}","name":"x","color":[1,2,3]}}"#);

        match mk(&format!("{},{}", plain("AAA"), r("BBB", "ZZZ"))) {
            LoadError::UnknownRealmParent { tag, parent } => {
                assert_eq!((tag.as_str(), parent.as_str()), ("BBB", "ZZZ"));
            }
            other => panic!("unexpected: {other}"),
        }
        // `NONE` (無所属) は宗主にできない。
        assert!(matches!(
            mk(&format!("{},{}", plain("AAA"), r("BBB", "none"))),
            LoadError::UnknownRealmParent { .. }
        ));
        assert!(matches!(
            mk(&format!("{},{}", plain("AAA"), r("BBB", "BBB"))),
            LoadError::SelfParent { tag } if tag == "BBB"
        ));
        // 2 者・3 者の輪、および輪へ繋がる尾 (DDD -> AAA -> BBB -> CCC -> AAA)。
        for body in [
            format!("{},{}", r("AAA", "BBB"), r("BBB", "AAA")),
            format!("{},{},{}", r("AAA", "BBB"), r("BBB", "CCC"), r("CCC", "AAA")),
            format!(
                "{},{},{},{}",
                r("DDD", "AAA"),
                r("AAA", "BBB"),
                r("BBB", "CCC"),
                r("CCC", "AAA")
            ),
        ] {
            match mk(&body) {
                LoadError::RealmParentCycle { cycle } => {
                    assert!(cycle.contains(" -> "), "{cycle}");
                    let tags: Vec<&str> = cycle.split(" -> ").collect();
                    assert_eq!(tags.first(), tags.last(), "輪は始点に戻る: {cycle}");
                    assert!(!cycle.contains("DDD"), "尾は輪に含めない: {cycle}");
                }
                other => panic!("unexpected: {other}"),
            }
        }
    }

    #[test]
    fn realm_parent_errors_roll_back_reload_and_keep_world_untouched() {
        let dir = Fixture::default().write();
        let mut w = load_from_dir(&dir).unwrap();
        w.step_n(9).unwrap();
        w.provinces[1].controller = Some(RealmId(2));
        let before = format!("{w:?}");

        for bad in [
            r#"[{"tag":"AAA","name":"a","color":[1,1,1],"parent":"ZZZ"}]"#,
            r#"[{"tag":"AAA","name":"a","color":[1,1,1],"parent":"AAA"}]"#,
            r#"[{"tag":"AAA","name":"a","color":[1,1,1],"parent":"BBB"},
                {"tag":"BBB","name":"b","color":[2,2,2],"parent":"AAA"}]"#,
        ] {
            std::fs::write(dir.join(REALMS_FILE), bad).unwrap();
            let err = w.reload_from_dir(&dir).unwrap_err();
            assert!(
                matches!(
                    err,
                    LoadError::UnknownRealmParent { .. }
                        | LoadError::SelfParent { .. }
                        | LoadError::RealmParentCycle { .. }
                ),
                "{err}"
            );
            assert_eq!(format!("{w:?}"), before, "World は無変更: {bad}");
            assert!(load_from_dir(&dir).is_err(), "起動時ロードも同じ理由で失敗する");
        }
        // 正しいデータへ直せば reload は成功し、tick は引き継がれる。
        std::fs::write(
            dir.join(REALMS_FILE),
            r#"[{"tag":"AAA","name":"a","color":[1,1,1]},{"tag":"BBB","name":"b","color":[2,2,2],"parent":"AAA"},
                {"tag":"CCC","name":"c","color":[3,3,3]}]"#,
        )
        .unwrap();
        w.reload_from_dir(&dir).unwrap();
        assert_eq!(w.clock.tick, 9);
        assert_eq!(w.realms[2].parent, Some(RealmId(1)));
    }

    #[test]
    fn legacy_countries_json_is_read_with_a_deprecation_warning() {
        let fixture = Fixture {
            realms_file: "data/countries.json",
            ..Fixture::default()
        };
        let dir = fixture.write();
        assert!(!dir.join(REALMS_FILE).exists());
        let (w, warnings) = load_from_dir_with_warnings(&dir).unwrap();
        assert_eq!(w.realms.len(), 4);
        assert!(w.realms.iter().all(|r| r.parent.is_none()), "旧形式は常に独立");
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].contains("countries.json") && warnings[0].contains("realms.json"),
            "{}",
            warnings[0]
        );
        // `load_from_dir` / reload も同じデータを読める。
        let mut w2 = load_from_dir(&dir).unwrap();
        let (events, warnings) = w2.reload_from_dir_with_warnings(&dir).unwrap();
        assert_eq!(events, vec![WorldEvent::WorldReloaded]);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn realms_json_takes_priority_over_countries_json_without_warning() {
        let dir = Fixture::default().write();
        std::fs::write(
            dir.join(LEGACY_COUNTRIES_FILE),
            r#"[{"tag":"OLD","name":"old","color":[9,9,9]}]"#,
        )
        .unwrap();
        let (w, warnings) = load_from_dir_with_warnings(&dir).unwrap();
        assert!(warnings.is_empty());
        assert!(w.realm_by_tag("AAA").is_some() && w.realm_by_tag("OLD").is_none());

        // 壊れた realms.json は countries.json へフォールバックせずそのエラーを返す。
        std::fs::write(dir.join(REALMS_FILE), "[oops").unwrap();
        match load_from_dir(&dir).unwrap_err() {
            LoadError::Json { file, .. } => assert!(file.contains("realms.json"), "{file}"),
            other => panic!("unexpected: {other}"),
        }
    }

    #[test]
    fn missing_realms_and_countries_json_reports_realms_json_io_error() {
        let dir = Fixture::default().write();
        std::fs::remove_file(dir.join(REALMS_FILE)).unwrap();
        match load_from_dir(&dir).unwrap_err() {
            LoadError::Io { file, .. } => assert!(file.contains("realms.json"), "{file}"),
            other => panic!("unexpected: {other}"),
        }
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
        w.step_n(5).unwrap();
        let ok_adj = r#"[{"from":1,"to":3,"kind":"canal"}]"#;
        std::fs::write(dir.join(ADJACENCIES_FILE), ok_adj).unwrap();
        w.reload_from_dir(&dir).unwrap();
        assert_eq!(w.clock.tick, 5, "clock is carried over by reload");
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

    /// M7a: 必須ファイルと `scenario.json`・`adjacencies.json` の綴り間違いは、黙って既定値にせず
    /// ファイル名とキー名の入ったロードエラーにする。
    #[test]
    fn misspelled_keys_are_rejected_with_file_and_key_name() {
        let realms = |extra: &str| format!(r#"[{{"tag":"AAA","name":"A","color":[1,2,3]{extra}}}]"#);
        let provinces = |root: &str, prov: &str| {
            format!(
                r#"{{"sea_rgb":[0,0,255]{root},"provinces":[
                    {{"id":1,"name":"P1","rgb":[1,1,1],"state_id":1{prov}}}]}}"#
            )
        };
        let state = r#"[{"id":1,"name":"S1","owner":"AAA","color":[10,10,10],"capital":1}]"#;
        let cases: Vec<(&str, String, &str)> = vec![
            (REALMS_FILE, realms(r#","stokpile":10"#), "stokpile"),
            (LEGACY_COUNTRIES_FILE, realms(r#","ai_profle":"x""#), "ai_profle"),
            (STATES_FILE, state.into(), "capital"),
            (PROVINCES_FILE, provinces(r#","wrapx":true"#, ""), "wrapx"),
            (PROVINCES_FILE, provinces("", r#","terain":"plains""#), "terain"),
            (SCENARIO_FILE, r#"{"rule":{}}"#.into(), "rule"),
            (SCENARIO_FILE, r#"{"labels":{"provnce":"郡"}}"#.into(), "provnce"),
            (SCENARIO_FILE, r#"{"calendar":{"month_name":[]}}"#.into(), "month_name"),
            (
                ADJACENCIES_FILE,
                r#"[{"from":1,"to":3,"kind":"strait","cost_multipler":2}]"#.into(),
                "cost_multipler",
            ),
        ];
        for (file, json, key) in cases {
            let dir = Fixture::default().write();
            if file == LEGACY_COUNTRIES_FILE {
                std::fs::remove_file(dir.join(REALMS_FILE)).unwrap();
            }
            std::fs::write(dir.join(file), json).unwrap();
            let err = load_from_dir(&dir).unwrap_err();
            assert!(matches!(err, LoadError::Json { .. }), "{file} {key}: {err}");
            let msg = err.to_string();
            let name = file.rsplit('/').next().unwrap();
            assert!(msg.contains(name) && msg.contains(&format!("`{key}`")), "{file} {key}: {msg}");
        }
    }

    #[test]
    fn blocked_and_through_adjacencies_validate_warn_and_affect_data_hash() {
        let mut f = Fixture::default();
        // P1(Land), P2(Land), P3(Land), P4(Sea), P5(Lake), P6(Impassable)
        // 行0 = [P1, P2, P3, P4(Sea)], 行1 = [P5(Lake), P6(Imp), Sea0, Sea0]
        f.provinces = r#"{"sea_rgb":[0,0,255],"provinces":[
            {"id":1,"name":"P1","rgb":[1,1,1],"state_id":1},
            {"id":2,"name":"P2","rgb":[2,2,2],"state_id":1},
            {"id":3,"name":"P3","rgb":[3,3,3],"state_id":2},
            {"id":4,"name":"S4","rgb":[4,4,4],"kind":"sea"},
            {"id":5,"name":"L5","rgb":[5,5,5],"kind":"lake"},
            {"id":6,"name":"I6","rgb":[6,6,6],"kind":"impassable","state_id":2}]}"#
            .into();
        let sea = [0, 0, 255];
        f.pixels = vec![
            [1, 1, 1],
            [2, 2, 2],
            [3, 3, 3],
            [4, 4, 4],
            [5, 5, 5],
            [6, 6, 6],
            sea,
            sea,
        ];
        let dir = f.write();
        let base_world = load_from_dir(&dir).unwrap();
        // P1-P2 は画素上で隣接している。
        assert!(base_world
            .adjacency()
            .neighbors(ProvinceId(1))
            .iter()
            .any(|e| e.to == ProvinceId(2)));

        // Blocked で P1-P2 の辺が消え、非隣接 P1-P3 の Blocked は警告 (エラーにはならない)。
        // Strait (1-6 はすでに画素非隣接、1-3 も非隣接) に sea/lake の through を付ける。
        std::fs::write(
            dir.join(ADJACENCIES_FILE),
            r#"[
                {"from":1,"to":2,"kind":"blocked"},
                {"from":1,"to":3,"kind":"blocked","cost_multiplier":2.0},
                {"from":2,"to":6,"kind":"strait","through":4},
                {"from":3,"to":1,"kind":"canal"}
            ]"#,
        )
        .unwrap();
        // 注意: 1-3 は Blocked と Canal が重複するので DuplicateAdjacency になるはず。
        assert!(matches!(
            load_from_dir(&dir).unwrap_err(),
            LoadError::DuplicateAdjacency { .. }
        ));

        // 正常ケース: P1-P2 を blocked、P1-P3 (非隣接) を blocked + cost_multiplier、
        // P1-P6 を strait + through: 4(sea)、P2-P3 を strait + through: 5(lake)。
        std::fs::write(
            dir.join(ADJACENCIES_FILE),
            r#"[
                {"from":1,"to":2,"kind":"blocked"},
                {"from":1,"to":3,"kind":"blocked","cost_multiplier":2.0},
                {"from":1,"to":6,"kind":"strait","through":4},
                {"from":2,"to":3,"kind":"strait","through":5}
            ]"#,
        )
        .unwrap();
        let (w, warnings) = load_from_dir_with_warnings(&dir).unwrap();
        assert!(!w
            .adjacency()
            .neighbors(ProvinceId(1))
            .iter()
            .any(|e| e.to == ProvinceId(2)));
        assert_eq!(w.adjacency().through(ProvinceId(1), ProvinceId(6)), Some(ProvinceId(4)));
        assert_eq!(w.adjacency().through(ProvinceId(3), ProvinceId(2)), Some(ProvinceId(5)));
        // 1-3 の blocked に対して cost_multiplier 無視 + 非隣接 の 2 件警告。
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert_ne!(w.data_hash(), base_world.data_hash());

        // through が陸地・通行不可・0・未定義ならロードエラー。
        for bad_through in [0u16, 2, 6, 99] {
            std::fs::write(
                dir.join(ADJACENCIES_FILE),
                format!(r#"[{{"from":1,"to":3,"kind":"strait","through":{bad_through}}}]"#),
            )
            .unwrap();
            let err = load_from_dir(&dir).unwrap_err();
            assert!(
                matches!(err, LoadError::InvalidAdjacencyThrough { through, .. } if through == bad_through),
                "bad_through={bad_through}: {err}"
            );
        }
    }

    // ---- ProvinceKind (Milestone 2.5 Step 3) ----

    #[test]
    fn loads_all_province_kinds_and_validates_state_and_controller() {
        let mut f = Fixture::default();
        // 4x2: P1(land, S1), P2(sea), P3(lake), P4(impassable without state), P5(impassable in S2)
        f.provinces = r#"{"sea_rgb":[0,0,255],"provinces":[
            {"id":1,"name":"Land","rgb":[1,1,1],"state_id":1},
            {"id":2,"name":"SeaTile","rgb":[2,2,2],"kind":"sea"},
            {"id":3,"name":"LakeTile","rgb":[3,3,3],"kind":"lake","state_id":null,"controller":null},
            {"id":4,"name":"Alps","rgb":[4,4,4],"kind":"impassable"},
            {"id":5,"name":"Sahara","rgb":[5,5,5],"kind":"impassable","state_id":2}]}"#
            .into();
        f.pixels = vec![
            [0, 0, 255],
            [1, 1, 1],
            [2, 2, 2],
            [3, 3, 3],
            [4, 4, 4],
            [5, 5, 5],
            [1, 1, 1],
            [2, 2, 2],
        ];
        let w = load_from_dir(f.write()).unwrap();
        assert_eq!(w.provinces[1].kind, ProvinceKind::Land);
        assert_eq!(w.provinces[1].state_id, Some(StateId(1)));
        assert_eq!(w.provinces[1].controller, Some(RealmId(1)));

        assert_eq!(w.provinces[2].kind, ProvinceKind::Sea);
        assert_eq!(w.provinces[2].state_id, None);
        assert_eq!(w.provinces[2].controller, None);

        assert_eq!(w.provinces[3].kind, ProvinceKind::Lake);
        assert_eq!(w.provinces[3].state_id, None);
        assert_eq!(w.provinces[3].controller, None);

        assert_eq!(w.provinces[4].kind, ProvinceKind::Impassable);
        assert_eq!(w.provinces[4].state_id, None);
        assert_eq!(w.provinces[4].controller, None);

        assert_eq!(w.provinces[5].kind, ProvinceKind::Impassable);
        assert_eq!(w.provinces[5].state_id, Some(StateId(2)));
        assert_eq!(w.provinces[5].controller, None);
        assert_eq!(w.states[2].provinces, vec![ProvinceId(5)]);
    }

    #[test]
    fn rejects_invalid_province_kind_state_or_controller() {
        let mk = |body: &str| {
            let mut f = Fixture::default();
            f.provinces = format!(r#"{{"sea_rgb":[0,0,255],"provinces":[{body}]}}"#);
            expect_err(f)
        };
        assert!(matches!(
            mk(r#"{"id":1,"name":"LandNoState","rgb":[1,1,1]}"#),
            LoadError::MissingProvinceState { province: 1 }
        ));
        assert!(matches!(
            mk(r#"{"id":1,"name":"SeaWithState","rgb":[1,1,1],"kind":"sea","state_id":1}"#),
            LoadError::UnexpectedProvinceState {
                province: 1,
                kind: ProvinceKind::Sea
            }
        ));
        assert!(matches!(
            mk(r#"{"id":1,"name":"LakeWithState","rgb":[1,1,1],"kind":"lake","state_id":1}"#),
            LoadError::UnexpectedProvinceState {
                province: 1,
                kind: ProvinceKind::Lake
            }
        ));
        assert!(matches!(
            mk(r#"{"id":1,"name":"SeaWithCtl","rgb":[1,1,1],"kind":"sea","controller":"AAA"}"#),
            LoadError::UnexpectedProvinceController {
                province: 1,
                kind: ProvinceKind::Sea
            }
        ));
        assert!(matches!(
            mk(r#"{"id":1,"name":"ImpassableWithCtl","rgb":[1,1,1],"kind":"impassable","state_id":1,"controller":"AAA"}"#),
            LoadError::UnexpectedProvinceController {
                province: 1,
                kind: ProvinceKind::Impassable
            }
        ));
        assert!(matches!(
            mk(r#"{"id":1,"name":"ImpassableBadState","rgb":[1,1,1],"kind":"impassable","state_id":99}"#),
            LoadError::UnknownProvinceState {
                province: 1,
                state_id: 99
            }
        ));
    }

    // ---- scenario.json / data_hash (Milestone 2.5 Step 4) ----

    fn write_scenario(dir: &Path, json: &str) {
        std::fs::write(dir.join(SCENARIO_FILE), json).unwrap();
    }

    const THIRTY_DAY_CALENDAR: &str = r#"{
        "start": { "year": 1936, "month": 1, "day": 1, "hour": 0 },
        "tick_unit": "hour",
        "calendar": {
            "month_days": [30,30,30,30,30,30,30,30,30,30,30,30],
            "month_names": null
        },
        "labels": { "realm": "国", "state": "州", "province": "郡" }
    }"#;

    #[test]
    fn scenario_json_absent_uses_current_defaults() {
        let dir = Fixture::default().write();
        assert!(!dir.join(SCENARIO_FILE).exists());
        let w = load_from_dir(&dir).unwrap();
        assert_eq!(w.scenario(), &crate::scenario::Scenario::default());
        assert_eq!(w.scenario().calendar.days_in_year(), 365);
        assert_eq!(w.scenario().labels.realm, "国家");
        assert_eq!(w.format_datetime(), "1936-01-01 00:00");
    }

    #[test]
    fn scenario_json_drives_calendar_boundaries_and_labels() {
        let dir = Fixture::default().write();
        write_scenario(&dir, THIRTY_DAY_CALENDAR);
        let (mut w, warnings) = load_from_dir_with_warnings(&dir).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(w.scenario().calendar.days_in_year(), 360);
        assert_eq!(w.scenario().calendar.month_count(), 12);
        assert_eq!(w.scenario().labels.realm, "国");
        assert_eq!(w.scenario().labels.state, "州");
        assert_eq!(w.scenario().labels.province, "郡");
        // month_names が無ければ数字表示 (既定と同じ書式)。
        assert_eq!(w.format_datetime(), "1936-01-01 00:00");
        assert_eq!(w.clock().format_datetime(), "1936-01-01 00:00");

        // 30 日で 1 か月: 1/30 23:00 → 24:00 で 2/1 (MonthChanged)。
        let events = w.step_n(29 * 24 + 23).unwrap();
        assert_eq!(w.format_datetime(), "1936-01-30 23:00");
        assert!(!events
            .iter()
            .any(|e| matches!(e, WorldEvent::MonthChanged { .. })));
        let events = w.step();
        assert_eq!(
            events,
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
                WorldEvent::TickAdvanced { tick: 30 * 24 },
            ]
        );

        // 1 年 = 360 日。1936-01-01 の 360 日後は 1937-01-01。
        let mut w2 = load_from_dir(&dir).unwrap();
        let events = w2.step_n(360 * 24).unwrap();
        assert_eq!(w2.format_datetime(), "1937-01-01 00:00");
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, WorldEvent::MonthChanged { .. }))
                .count(),
            12
        );
    }

    #[test]
    fn scenario_start_date_and_month_names_are_displayed() {
        let dir = Fixture::default().write();
        write_scenario(
            &dir,
            r#"{
                "start": { "year": 1940, "month": 5, "day": 30, "hour": 12 },
                "tick_unit": "hour",
                "calendar": {
                    "month_days": [31,28,31,30,31,30,31,31,30,31,30,31],
                    "month_names": ["M1","M2","M3","M4","M5","M6","M7","M8","M9","M10","M11","M12"]
                }
            }"#,
        );
        let mut w = load_from_dir(&dir).unwrap();
        assert_eq!(w.scenario().labels, crate::scenario::Labels::default());
        assert_eq!(w.format_datetime(), "1940-M5-30 12:00");
        assert_eq!(w.clock().format_datetime(), "1940-05-30 12:00");
        // 12 時間で翌日 00:00。開始時刻が 12 時でも日跨ぎイベントは 00 時基準。
        let events = w.step_n(12).unwrap();
        assert_eq!(w.format_datetime(), "1940-M5-31 00:00");
        assert!(events.contains(&WorldEvent::DayChanged {
            year: 1940,
            month: 5,
            day: 31
        }));
        assert!(!events
            .iter()
            .any(|e| matches!(e, WorldEvent::MonthChanged { .. })));
        // 5 月は 31 日なので、もう 1 日で 6/1。
        let events = w.step_n(24).unwrap();
        assert_eq!(w.format_datetime(), "1940-M6-01 00:00");
        assert!(events.contains(&WorldEvent::MonthChanged {
            year: 1940,
            month: 6
        }));
        assert_eq!(w.scenario().month_text(6), "M6");
        assert_eq!(w.scenario().month_text(0), "00");
    }

    #[test]
    fn invalid_scenario_rolls_back_reload_and_keeps_world() {
        let dir = Fixture::default().write();
        let mut w = load_from_dir(&dir).unwrap();
        w.step_n(5).unwrap();

        let bad_scenarios = [
            r#"{ "calendar": { "month_days": [] } }"#,
            r#"{ "calendar": { "month_days": [31,0,31] } }"#,
            r#"{ "calendar": { "month_days": [1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17] } }"#,
            r#"{ "calendar": { "month_days": [30,30], "month_names": ["a"] } }"#,
            r#"{ "start": { "year": 1936, "month": 13, "day": 1, "hour": 0 } }"#,
            r#"{ "start": { "year": 1936, "month": 2, "day": 29, "hour": 0 } }"#,
            r#"{ "start": { "year": 1936, "month": 1, "day": 1, "hour": 24 } }"#,
        ];
        for bad in bad_scenarios {
            write_scenario(&dir, bad);
            let before = format!("{w:?}");
            let err = w.reload_from_dir(&dir).unwrap_err();
            assert!(
                matches!(err, LoadError::InvalidScenarioCalendar { .. }),
                "{bad}: {err}"
            );
            assert_eq!(format!("{w:?}"), before, "World は無変更: {bad}");
            assert!(load_from_dir(&dir).is_err(), "起動時ロードも失敗する: {bad}");
        }
        // JSON 自体が壊れている場合もロールバック。
        write_scenario(&dir, "{oops");
        let before = format!("{w:?}");
        assert!(matches!(
            w.reload_from_dir(&dir).unwrap_err(),
            LoadError::Json { .. }
        ));
        assert_eq!(format!("{w:?}"), before);
        assert_eq!(w.clock.tick, 5);

        // 正しい暦へ直せば reload 成功。tick は引き継ぐ。
        write_scenario(&dir, THIRTY_DAY_CALENDAR);
        w.reload_from_dir(&dir).unwrap();
        assert_eq!(w.clock.tick, 5);
        assert_eq!(w.scenario().calendar.days_in_year(), 360);
        assert_eq!(w.format_datetime(), "1936-01-01 05:00");
    }

    #[test]
    fn reload_uses_new_scenario_calendar_but_keeps_tick() {
        let dir = Fixture::default().write();
        let mut w = load_from_dir(&dir).unwrap();
        w.step_n(100).unwrap();
        assert_eq!(w.format_datetime(), "1936-01-05 04:00");

        write_scenario(
            &dir,
            r#"{ "start": { "year": 2000, "month": 3, "day": 1, "hour": 0 },
                 "calendar": { "month_days": [30,30,30,30,30,30,30,30,30,30,30,30] } }"#,
        );
        w.reload_from_dir(&dir).unwrap();
        assert_eq!(w.clock.tick, 100, "tick だけ引き継ぐ");
        assert_eq!(w.clock().start_year, 2000);
        assert_eq!(w.clock().calendar.days_in_year(), 360);
        assert_eq!(w.format_datetime(), "2000-03-05 04:00");

        // scenario.json を消すと既定暦へ戻る (tick は同じ)。
        std::fs::remove_file(dir.join(SCENARIO_FILE)).unwrap();
        w.reload_from_dir(&dir).unwrap();
        assert_eq!(w.clock.tick, 100);
        assert_eq!(w.clock().calendar.days_in_year(), 365);
        assert_eq!(w.format_datetime(), "1936-01-05 04:00");
    }

    #[test]
    fn data_hash_is_stable_across_json_formatting_and_changes_with_values() {
        let dir_a = Fixture::default().write();
        write_scenario(&dir_a, THIRTY_DAY_CALENDAR);
        let wa = load_from_dir(&dir_a).unwrap();

        // 改行コード・空白・キー順だけを変えた同じデータ。
        let mut b = Fixture::default();
        b.realms = b.realms.replace(',', " ,\r\n");
        b.states = b.states.replace(',', " ,\r\n");
        b.provinces = b.provinces.replace(',', " ,\r\n");
        let dir_b = b.write();
        write_scenario(
            &dir_b,
            "{\r\n  \"labels\" : {\r\n    \"province\" : \"郡\", \"state\" : \"州\", \"realm\" : \"国\"\r\n  },\r\n  \"calendar\" : {\r\n    \"month_names\" : null,\r\n    \"month_days\" : [ 30,30,30,30,30,30,30,30,30,30,30,30 ]\r\n  },\r\n  \"tick_unit\" : \"hour\",\r\n  \"start\" : { \"hour\" : 0, \"day\" : 1, \"month\" : 1, \"year\" : 1936 }\r\n}\r\n",
        );
        let wb = load_from_dir(&dir_b).unwrap();
        assert_eq!(
            wa.data_hash(),
            wb.data_hash(),
            "空白・CRLF・キー順ではハッシュが変わらない"
        );

        // tick・dirty フラグは対象外。
        let mut wc = wa.clone();
        wc.step_n(7).unwrap();
        wc.lookup_dirty = false;
        wc.id_texture_dirty = false;
        assert_eq!(wa.data_hash(), wc.data_hash());

        // 値が 1 つ違えば不一致 (ステートの色)。
        let mut c = Fixture::default();
        c.states = c.states.replace("[10,10,10]", "[11,10,10]");
        let dir_c = c.write();
        write_scenario(&dir_c, THIRTY_DAY_CALENDAR);
        let wd = load_from_dir(&dir_c).unwrap();
        assert_ne!(wa.data_hash(), wd.data_hash());

        // scenario の値 (ラベル) でも不一致。
        write_scenario(&dir_b, &THIRTY_DAY_CALENDAR.replace("\"国\"", "\"王国\""));
        let we = load_from_dir(&dir_b).unwrap();
        assert_ne!(wa.data_hash(), we.data_hash());

        // 暦の違いも不一致。
        write_scenario(
            &dir_b,
            &THIRTY_DAY_CALENDAR.replace(
                "[30,30,30,30,30,30,30,30,30,30,30,30]",
                "[31,28,31,30,31,30,31,31,30,31,30,31]",
            ),
        );
        let wf = load_from_dir(&dir_b).unwrap();
        assert_ne!(wa.data_hash(), wf.data_hash());

        // 同じデータを 2 回ロードしても同じ (決定論的)。
        assert_eq!(wa.data_hash(), load_from_dir(&dir_a).unwrap().data_hash());
    }

    // ---- seed / PRNG (Milestone 3a Step 2) ----

    #[test]
    fn scenario_seed_initializes_rng_but_not_data_hash() {
        let without = Fixture::default().write();
        write_scenario(&without, THIRTY_DAY_CALENDAR);
        let w0 = load_from_dir(&without).unwrap();
        assert_eq!(w0.scenario().seed, 0);
        assert_eq!(w0.rng(), &crate::rng::SimRng::from_seed(0));

        let with = Fixture::default().write();
        write_scenario(
            &with,
            &THIRTY_DAY_CALENDAR.replace("\"labels\"", "\"seed\": 12345, \"labels\""),
        );
        let w1 = load_from_dir(&with).unwrap();
        assert_eq!(w1.scenario().seed, 12345);
        assert_eq!(w1.rng(), &crate::rng::SimRng::from_seed(12345));
        assert_eq!(w0.data_hash(), w1.data_hash(), "seed は data_hash に含めない");
        assert_ne!(w0.state_hash(), w1.state_hash(), "PRNG 状態は state_hash に含める");

        // seed: 0 を明示しても省略と同じ。
        write_scenario(
            &with,
            &THIRTY_DAY_CALENDAR.replace("\"labels\"", "\"seed\": 0, \"labels\""),
        );
        let w2 = load_from_dir(&with).unwrap();
        assert_eq!(w0.data_hash(), w2.data_hash());
        assert_eq!(w0.state_hash(), w2.state_hash());
    }

    #[test]
    fn reseed_overrides_scenario_seed() {
        let mut w = load_from_dir(Fixture::default().write()).unwrap();
        let tick_before = w.clock.tick;
        w.reseed(7);
        assert_eq!(w.rng(), &crate::rng::SimRng::from_seed(7));
        assert_eq!(w.clock.tick, tick_before);
    }

    #[test]
    fn reload_carries_rng_state_like_tick() {
        let dir = Fixture::default().write();
        write_scenario(&dir, &THIRTY_DAY_CALENDAR.replace("\"labels\"", "\"seed\": 1, \"labels\""));
        let mut w = load_from_dir(&dir).unwrap();
        w.step_n(3).unwrap();
        w.rng_mut().next_u64();
        let carried = w.rng().clone();

        // 新しい seed にしても reload では初期化し直さない。
        write_scenario(&dir, &THIRTY_DAY_CALENDAR.replace("\"labels\"", "\"seed\": 2, \"labels\""));
        w.reload_from_dir(&dir).unwrap();
        assert_eq!(w.rng(), &carried);
        assert_eq!(w.clock.tick, 3);
        assert_eq!(w.scenario().seed, 2);

        // reload 失敗時も PRNG は変わらない。
        write_scenario(&dir, r#"{ "calendar": { "month_days": [] } }"#);
        assert!(w.reload_from_dir(&dir).is_err());
        assert_eq!(w.rng(), &carried);
    }
}
