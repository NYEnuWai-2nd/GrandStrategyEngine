mod hoi4;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use clap::{Args, Parser, Subcommand};
use image::{ImageBuffer, Rgb, RgbImage};
use serde::Serialize;
use serde_json::Value;

pub(crate) const SEA_RGB: [u8; 3] = [18, 38, 64];

#[derive(Parser, Debug)]
#[command(
    name = "gsg-mapgen",
    about = "Map rasterizer and HoI4 mod converter for GrandStrategyEngine",
    args_conflicts_with_subcommands = true
)]
struct RootCli {
    #[command(subcommand)]
    command: Option<Commands>,

    #[command(flatten)]
    japan: Cli,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Generate the 47-prefecture Japan map (default)
    Japan(Cli),
    /// Convert a HoI4 mod map (provinces.bmp + definition.csv + mod dir) with individual sea/lake provinces
    Hoi4(hoi4::Hoi4Args),
}

#[derive(Args, Debug)]
struct Cli {
    /// Input Natural Earth Japan Admin-1 GeoJSON path
    #[arg(long, default_value = "tools/source_data/ne_10m_japan_admin1.geojson")]
    input: PathBuf,

    /// Output province PNG path
    #[arg(long, default_value = "assets/map/japan_provinces.png")]
    output_png: PathBuf,

    /// Output JSON data directory (realms.json, states.json, provinces.json)
    #[arg(long, default_value = "assets/data")]
    output_data_dir: PathBuf,

    /// Output image width in pixels
    #[arg(long, default_value_t = 2048)]
    width: u32,

    /// Output image height in pixels
    #[arg(long, default_value_t = 2048)]
    height: u32,

    /// Minimum east longitude in degrees
    #[arg(long, default_value_t = 127.0)]
    lon_min: f64,

    /// Maximum east longitude in degrees
    #[arg(long, default_value_t = 146.2)]
    lon_max: f64,

    /// Minimum north latitude in degrees
    #[arg(long, default_value_t = 26.0)]
    lat_min: f64,

    /// Maximum north latitude in degrees
    #[arg(long, default_value_t = 45.8)]
    lat_max: f64,

    /// Reference center latitude for cos(lat) equirectangular aspect correction
    #[arg(long, default_value_t = 36.0)]
    center_lat: f64,

    /// Margin ratio on each side of the output canvas (0.0 .. 0.25)
    #[arg(long, default_value_t = 0.025)]
    margin_ratio: f64,

    /// Minimum connected component size in pixels (smaller isolated islands become sea, except largest per prefecture)
    #[arg(long, default_value_t = 8)]
    min_island_pixels: usize,
}

#[derive(Clone, Copy)]
struct PrefectureMeta {
    id: u8,
    iso_3166_2: &'static str,
    name_ja: &'static str,
    state_id: u8,
    aliases: &'static [&'static str],
}

const PREFECTURES: [PrefectureMeta; 47] = [
    PrefectureMeta { id: 1, iso_3166_2: "JP-01", name_ja: "北海道", state_id: 1, aliases: &["hokkaido", "hokkaidō"] },
    PrefectureMeta { id: 2, iso_3166_2: "JP-02", name_ja: "青森県", state_id: 2, aliases: &["aomori"] },
    PrefectureMeta { id: 3, iso_3166_2: "JP-03", name_ja: "岩手県", state_id: 2, aliases: &["iwate"] },
    PrefectureMeta { id: 4, iso_3166_2: "JP-04", name_ja: "宮城県", state_id: 2, aliases: &["miyagi"] },
    PrefectureMeta { id: 5, iso_3166_2: "JP-05", name_ja: "秋田県", state_id: 2, aliases: &["akita"] },
    PrefectureMeta { id: 6, iso_3166_2: "JP-06", name_ja: "山形県", state_id: 2, aliases: &["yamagata"] },
    PrefectureMeta { id: 7, iso_3166_2: "JP-07", name_ja: "福島県", state_id: 2, aliases: &["fukushima"] },
    PrefectureMeta { id: 8, iso_3166_2: "JP-08", name_ja: "茨城県", state_id: 3, aliases: &["ibaraki"] },
    PrefectureMeta { id: 9, iso_3166_2: "JP-09", name_ja: "栃木県", state_id: 3, aliases: &["tochigi"] },
    PrefectureMeta { id: 10, iso_3166_2: "JP-10", name_ja: "群馬県", state_id: 3, aliases: &["gunma"] },
    PrefectureMeta { id: 11, iso_3166_2: "JP-11", name_ja: "埼玉県", state_id: 3, aliases: &["saitama"] },
    PrefectureMeta { id: 12, iso_3166_2: "JP-12", name_ja: "千葉県", state_id: 3, aliases: &["chiba"] },
    PrefectureMeta { id: 13, iso_3166_2: "JP-13", name_ja: "東京都", state_id: 3, aliases: &["tokyo", "tōkyō"] },
    PrefectureMeta { id: 14, iso_3166_2: "JP-14", name_ja: "神奈川県", state_id: 3, aliases: &["kanagawa"] },
    PrefectureMeta { id: 15, iso_3166_2: "JP-15", name_ja: "新潟県", state_id: 4, aliases: &["niigata"] },
    PrefectureMeta { id: 16, iso_3166_2: "JP-16", name_ja: "富山県", state_id: 4, aliases: &["toyama"] },
    PrefectureMeta { id: 17, iso_3166_2: "JP-17", name_ja: "石川県", state_id: 4, aliases: &["ishikawa"] },
    PrefectureMeta { id: 18, iso_3166_2: "JP-18", name_ja: "福井県", state_id: 4, aliases: &["fukui"] },
    PrefectureMeta { id: 19, iso_3166_2: "JP-19", name_ja: "山梨県", state_id: 4, aliases: &["yamanashi"] },
    PrefectureMeta { id: 20, iso_3166_2: "JP-20", name_ja: "長野県", state_id: 4, aliases: &["nagano"] },
    PrefectureMeta { id: 21, iso_3166_2: "JP-21", name_ja: "岐阜県", state_id: 4, aliases: &["gifu"] },
    PrefectureMeta { id: 22, iso_3166_2: "JP-22", name_ja: "静岡県", state_id: 4, aliases: &["shizuoka"] },
    PrefectureMeta { id: 23, iso_3166_2: "JP-23", name_ja: "愛知県", state_id: 4, aliases: &["aichi"] },
    PrefectureMeta { id: 24, iso_3166_2: "JP-24", name_ja: "三重県", state_id: 5, aliases: &["mie"] },
    PrefectureMeta { id: 25, iso_3166_2: "JP-25", name_ja: "滋賀県", state_id: 5, aliases: &["shiga"] },
    PrefectureMeta { id: 26, iso_3166_2: "JP-26", name_ja: "京都府", state_id: 5, aliases: &["kyoto", "kyōto"] },
    PrefectureMeta { id: 27, iso_3166_2: "JP-27", name_ja: "大阪府", state_id: 5, aliases: &["osaka", "ōsaka"] },
    PrefectureMeta { id: 28, iso_3166_2: "JP-28", name_ja: "兵庫県", state_id: 5, aliases: &["hyogo", "hyōgo"] },
    PrefectureMeta { id: 29, iso_3166_2: "JP-29", name_ja: "奈良県", state_id: 5, aliases: &["nara"] },
    PrefectureMeta { id: 30, iso_3166_2: "JP-30", name_ja: "和歌山県", state_id: 5, aliases: &["wakayama"] },
    PrefectureMeta { id: 31, iso_3166_2: "JP-31", name_ja: "鳥取県", state_id: 6, aliases: &["tottori"] },
    PrefectureMeta { id: 32, iso_3166_2: "JP-32", name_ja: "島根県", state_id: 6, aliases: &["shimane"] },
    PrefectureMeta { id: 33, iso_3166_2: "JP-33", name_ja: "岡山県", state_id: 6, aliases: &["okayama"] },
    PrefectureMeta { id: 34, iso_3166_2: "JP-34", name_ja: "広島県", state_id: 6, aliases: &["hiroshima"] },
    PrefectureMeta { id: 35, iso_3166_2: "JP-35", name_ja: "山口県", state_id: 6, aliases: &["yamaguchi"] },
    PrefectureMeta { id: 36, iso_3166_2: "JP-36", name_ja: "徳島県", state_id: 7, aliases: &["tokushima"] },
    PrefectureMeta { id: 37, iso_3166_2: "JP-37", name_ja: "香川県", state_id: 7, aliases: &["kagawa"] },
    PrefectureMeta { id: 38, iso_3166_2: "JP-38", name_ja: "愛媛県", state_id: 7, aliases: &["ehime"] },
    PrefectureMeta { id: 39, iso_3166_2: "JP-39", name_ja: "高知県", state_id: 7, aliases: &["kochi", "kōchi"] },
    PrefectureMeta { id: 40, iso_3166_2: "JP-40", name_ja: "福岡県", state_id: 8, aliases: &["fukuoka"] },
    PrefectureMeta { id: 41, iso_3166_2: "JP-41", name_ja: "佐賀県", state_id: 8, aliases: &["saga"] },
    PrefectureMeta { id: 42, iso_3166_2: "JP-42", name_ja: "長崎県", state_id: 8, aliases: &["nagasaki"] },
    PrefectureMeta { id: 43, iso_3166_2: "JP-43", name_ja: "熊本県", state_id: 8, aliases: &["kumamoto"] },
    PrefectureMeta { id: 44, iso_3166_2: "JP-44", name_ja: "大分県", state_id: 8, aliases: &["oita", "ōita"] },
    PrefectureMeta { id: 45, iso_3166_2: "JP-45", name_ja: "宮崎県", state_id: 8, aliases: &["miyazaki"] },
    PrefectureMeta { id: 46, iso_3166_2: "JP-46", name_ja: "鹿児島県", state_id: 8, aliases: &["kagoshima"] },
    PrefectureMeta { id: 47, iso_3166_2: "JP-47", name_ja: "沖縄県", state_id: 8, aliases: &["okinawa"] },
];

#[derive(Serialize)]
struct RealmJson {
    tag: &'static str,
    name: &'static str,
    color: [u8; 3],
}

#[derive(Serialize)]
struct StateJson {
    id: u8,
    name: &'static str,
    owner: &'static str,
    color: [u8; 3],
}

#[derive(Serialize)]
struct ProvinceJson {
    id: u8,
    name: &'static str,
    rgb: [u8; 3],
    state_id: u8,
}

#[derive(Serialize)]
struct ProvincesFileJson {
    sea_rgb: [u8; 3],
    provinces: Vec<ProvinceJson>,
}

struct Projection {
    lon_min: f64,
    lat_max: f64,
    cos_lat: f64,
    scale: f64,
    offset_x: f64,
    offset_y: f64,
    drawn_w: f64,
    drawn_h: f64,
}

impl Projection {
    fn new(cli: &Cli) -> Result<Self, String> {
        if !(0.0..0.25).contains(&cli.margin_ratio) {
            return Err(format!("margin_ratio must be in [0.0, 0.25), got {}", cli.margin_ratio));
        }
        if cli.lon_max <= cli.lon_min || cli.lat_max <= cli.lat_min {
            return Err("Invalid lon/lat bounds: max must be greater than min".to_string());
        }
        let cos_lat = cli.center_lat.to_radians().cos();
        let geo_w = (cli.lon_max - cli.lon_min) * cos_lat;
        let geo_h = cli.lat_max - cli.lat_min;
        let avail_w = cli.width as f64 * (1.0 - 2.0 * cli.margin_ratio);
        let avail_h = cli.height as f64 * (1.0 - 2.0 * cli.margin_ratio);
        let scale = (avail_w / geo_w).min(avail_h / geo_h);
        let drawn_w = geo_w * scale;
        let drawn_h = geo_h * scale;
        let offset_x = (cli.width as f64 - drawn_w) * 0.5;
        let offset_y = (cli.height as f64 - drawn_h) * 0.5;

        Ok(Self {
            lon_min: cli.lon_min,
            lat_max: cli.lat_max,
            cos_lat,
            scale,
            offset_x,
            offset_y,
            drawn_w,
            drawn_h,
        })
    }

    #[inline]
    fn project(&self, lon: f64, lat: f64) -> (f64, f64) {
        let x = self.offset_x + (lon - self.lon_min) * self.cos_lat * self.scale;
        let y = self.offset_y + (self.lat_max - lat) * self.scale;
        (x, y)
    }

    fn crop_pixel_bounds(&self, width: u32, height: u32) -> (usize, usize, usize, usize) {
        let x_min = (self.offset_x - 0.5).ceil().max(0.0) as usize;
        let x_max_excl = ((self.offset_x + self.drawn_w - 0.5).floor() + 1.0)
            .clamp(0.0, width as f64) as usize;
        let y_min = (self.offset_y - 0.5).ceil().max(0.0) as usize;
        let y_max_excl = ((self.offset_y + self.drawn_h - 0.5).floor() + 1.0)
            .clamp(0.0, height as f64) as usize;
        (x_min, x_max_excl, y_min, y_max_excl)
    }
}

type Ring = Vec<(f64, f64)>;

struct ProjectedPolygon {
    province_id: u8,
    rings: Vec<Ring>,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

fn resolve_prefecture(props: &Value) -> Option<&'static PrefectureMeta> {
    if let Some(iso) = props.get("iso_3166_2").and_then(Value::as_str) {
        let trimmed = iso.trim();
        if let Some(meta) = PREFECTURES.iter().find(|p| p.iso_3166_2 == trimmed) {
            return Some(meta);
        }
    }
    if let Some(name_ja) = props.get("name_ja").and_then(Value::as_str) {
        let trimmed = name_ja.trim();
        if let Some(meta) = PREFECTURES.iter().find(|p| p.name_ja == trimmed) {
            return Some(meta);
        }
    }
    for key in ["name", "name_en", "gn_name", "woe_name"] {
        if let Some(raw) = props.get(key).and_then(Value::as_str) {
            let norm = raw
                .trim()
                .to_lowercase()
                .replace(" prefecture", "")
                .replace("-ken", "")
                .replace("-fu", "")
                .replace("-to", "");
            if let Some(meta) = PREFECTURES
                .iter()
                .find(|p| p.aliases.iter().any(|&a| a == norm))
            {
                return Some(meta);
            }
        }
    }
    None
}

fn parse_ring(ring_val: &Value, proj: &Projection) -> Result<Ring, String> {
    let coords = ring_val
        .as_array()
        .ok_or_else(|| "Ring must be an array of coordinates".to_string())?;
    let mut ring = Vec::with_capacity(coords.len());
    for pt in coords {
        let arr = pt
            .as_array()
            .ok_or_else(|| "Coordinate must be an array".to_string())?;
        if arr.len() < 2 {
            return Err("Coordinate has fewer than 2 elements".to_string());
        }
        let lon = arr[0].as_f64().ok_or_else(|| "Invalid lon".to_string())?;
        let lat = arr[1].as_f64().ok_or_else(|| "Invalid lat".to_string())?;
        ring.push(proj.project(lon, lat));
    }
    Ok(ring)
}

fn parse_polygon(
    rings_val: &[Value],
    province_id: u8,
    proj: &Projection,
) -> Result<Option<ProjectedPolygon>, String> {
    if rings_val.is_empty() {
        return Ok(None);
    }
    let mut rings = Vec::with_capacity(rings_val.len());
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for (idx, rv) in rings_val.iter().enumerate() {
        let ring = parse_ring(rv, proj)?;
        if ring.len() < 3 {
            continue;
        }
        if idx == 0 {
            for &(x, y) in &ring {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
        rings.push(ring);
    }

    if rings.is_empty() || !min_x.is_finite() {
        return Ok(None);
    }

    Ok(Some(ProjectedPolygon {
        province_id,
        rings,
        min_x,
        max_x,
        min_y,
        max_y,
    }))
}

fn load_polygons(geojson_path: &Path, proj: &Projection) -> Result<Vec<ProjectedPolygon>, String> {
    let text = fs::read_to_string(geojson_path)
        .map_err(|e| format!("Failed to read {}: {e}", geojson_path.display()))?;
    let root: Value = serde_json::from_str(&text)
        .map_err(|e| format!("Failed to parse GeoJSON {}: {e}", geojson_path.display()))?;
    let features = root
        .get("features")
        .and_then(Value::as_array)
        .ok_or_else(|| "GeoJSON missing features array".to_string())?;

    let mut seen_ids = HashSet::new();
    let mut polygons = Vec::new();

    for feat in features {
        let props = feat.get("properties").unwrap_or(&Value::Null);
        let adm0 = props.get("adm0_a3").and_then(Value::as_str);
        let iso_a2 = props.get("iso_a2").and_then(Value::as_str);
        if adm0 != Some("JPN") && iso_a2 != Some("JP") {
            continue;
        }
        let meta = resolve_prefecture(props).ok_or_else(|| {
            format!("Could not resolve Japanese prefecture for feature properties: {props}")
        })?;
        seen_ids.insert(meta.id);

        let geom = feat
            .get("geometry")
            .ok_or_else(|| format!("Feature {} missing geometry", meta.iso_3166_2))?;
        let geom_type = geom
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("Feature {} missing geometry.type", meta.iso_3166_2))?;
        let coords = geom
            .get("coordinates")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("Feature {} missing geometry.coordinates", meta.iso_3166_2))?;

        match geom_type {
            "Polygon" => {
                if let Some(poly) = parse_polygon(coords, meta.id, proj)? {
                    polygons.push(poly);
                }
            }
            "MultiPolygon" => {
                for poly_val in coords {
                    let rings_val = poly_val
                        .as_array()
                        .ok_or_else(|| "MultiPolygon element must be an array".to_string())?;
                    if let Some(poly) = parse_polygon(rings_val, meta.id, proj)? {
                        polygons.push(poly);
                    }
                }
            }
            other => {
                return Err(format!("Unsupported geometry type {other} for {}", meta.iso_3166_2));
            }
        }
    }

    if seen_ids.len() != 47 {
        let missing: Vec<_> = PREFECTURES
            .iter()
            .filter(|p| !seen_ids.contains(&p.id))
            .map(|p| format!("{} ({})", p.iso_3166_2, p.name_ja))
            .collect();
        return Err(format!(
            "Expected all 47 prefectures, found {}. Missing: {:?}",
            seen_ids.len(),
            missing
        ));
    }

    Ok(polygons)
}

/// Deterministic scanline rasterization at exact pixel centers (x + 0.5, y + 0.5)
/// using the even-odd rule across exterior + interior (hole) rings, without AA.
fn rasterize_polygons(
    polygons: &[ProjectedPolygon],
    proj: &Projection,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut grid = vec![0u8; w * h];
    let (crop_x_min, crop_x_max, crop_y_min, crop_y_max) = proj.crop_pixel_bounds(width, height);

    let mut xs = Vec::with_capacity(64);
    for poly in polygons {
        if poly.max_x < crop_x_min as f64 + 0.5
            || poly.min_x > crop_x_max as f64 - 0.5
            || poly.max_y < crop_y_min as f64 + 0.5
            || poly.min_y > crop_y_max as f64 - 0.5
        {
            continue;
        }

        let y_start = ((poly.min_y - 0.5).ceil().max(crop_y_min as f64)) as usize;
        let y_end_excl = (((poly.max_y - 0.5).floor() + 1.0).min(crop_y_max as f64)) as usize;
        if y_start >= y_end_excl {
            continue;
        }

        for y in y_start..y_end_excl {
            let cy = y as f64 + 0.5;
            xs.clear();

            for ring in &poly.rings {
                let n = ring.len();
                for i in 0..n {
                    let (x0, y0) = ring[i];
                    let (x1, y1) = ring[(i + 1) % n];
                    if (y0 <= cy && y1 > cy) || (y1 <= cy && y0 > cy) {
                        let t = (cy - y0) / (y1 - y0);
                        xs.push(x0 + t * (x1 - x0));
                    }
                }
            }

            if xs.len() < 2 {
                continue;
            }
            xs.sort_by(f64::total_cmp);

            let row_offset = y * w;
            for &[x_left, x_right] in xs.as_chunks::<2>().0 {
                if x_right <= x_left {
                    continue;
                }
                let x_start = ((x_left - 0.5).ceil().max(crop_x_min as f64)) as usize;
                let x_end_excl = (((x_right - 0.5).ceil()).min(crop_x_max as f64)) as usize;
                for x in x_start..x_end_excl {
                    grid[row_offset + x] = poly.province_id;
                }
            }
        }
    }

    grid
}

/// 4-connected component filtering: absorbs isolated components smaller than `min_pixels`
/// into sea (0), while always preserving the largest connected component per prefecture.
fn filter_small_islands(
    grid: &mut [u8],
    width: usize,
    height: usize,
    min_pixels: usize,
) -> (usize, usize) {
    let total = width * height;
    let mut visited = vec![false; total];
    let mut by_pref: Vec<Vec<Vec<usize>>> = vec![Vec::new(); 48];
    let mut queue = VecDeque::new();

    for start in 0..total {
        let id = grid[start];
        if id == 0 || visited[start] {
            continue;
        }
        visited[start] = true;
        queue.push_back(start);
        let mut comp = Vec::new();

        while let Some(idx) = queue.pop_front() {
            comp.push(idx);
            let x = idx % width;
            let y = idx / width;

            let neighbors = [
                (x > 0).then(|| idx - 1),
                (x + 1 < width).then(|| idx + 1),
                (y > 0).then(|| idx - width),
                (y + 1 < height).then(|| idx + width),
            ];
            for n_opt in neighbors.into_iter().flatten() {
                if !visited[n_opt] && grid[n_opt] == id {
                    visited[n_opt] = true;
                    queue.push_back(n_opt);
                }
            }
        }

        by_pref[id as usize].push(comp);
    }

    let mut removed_components = 0usize;
    let mut removed_pixels = 0usize;

    for comps in by_pref.iter().skip(1) {
        if comps.is_empty() {
            continue;
        }
        let largest_idx = comps
            .iter()
            .enumerate()
            .max_by_key(|(_, c)| c.len())
            .map(|(i, _)| i)
            .unwrap();

        for (idx, comp) in comps.iter().enumerate() {
            if idx != largest_idx && comp.len() < min_pixels {
                removed_components += 1;
                removed_pixels += comp.len();
                for &p in comp {
                    grid[p] = 0;
                }
            }
        }
    }

    (removed_components, removed_pixels)
}

pub(crate) fn hsv_to_rgb(h_deg: f64, s: f64, v: f64) -> [u8; 3] {
    let h = ((h_deg % 360.0) + 360.0) % 360.0;
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn generate_palette() -> Result<[[u8; 3]; 48], String> {
    let mut palette = [[0u8; 3]; 48];
    palette[0] = SEA_RGB;
    let mut used = HashSet::new();
    used.insert(SEA_RGB);

    const GOLDEN_ANGLE: f64 = 137.507_764_050_037_85;
    for i in 0..47usize {
        let hue = (i as f64 * GOLDEN_ANGLE) % 360.0;
        let sat = match i % 3 {
            0 => 0.72,
            1 => 0.55,
            _ => 0.86,
        };
        let val = match (i / 3) % 3 {
            0 => 0.90,
            1 => 0.76,
            _ => 0.97,
        };
        let rgb = hsv_to_rgb(hue, sat, val);
        if !used.insert(rgb) {
            return Err(format!("Palette color collision at index {i}: {rgb:?}"));
        }
        palette[i + 1] = rgb;
    }

    Ok(palette)
}

fn write_png(
    path: &Path,
    grid: &[u8],
    palette: &[[u8; 3]; 48],
    width: u32,
    height: u32,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory {}: {e}", parent.display()))?;
    }
    let mut img: RgbImage = ImageBuffer::new(width, height);
    for (idx, &id) in grid.iter().enumerate() {
        let x = (idx as u32) % width;
        let y = (idx as u32) / width;
        img.put_pixel(x, y, Rgb(palette[id as usize]));
    }
    img.save(path)
        .map_err(|e| format!("Failed to save PNG {}: {e}", path.display()))?;
    Ok(())
}

fn write_json_assets(dir: &Path, palette: &[[u8; 3]; 48]) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|e| format!("Failed to create directory {}: {e}", dir.display()))?;

    let realms = vec![
        RealmJson { tag: "EJP", name: "東日本連邦", color: [68, 122, 188] },
        RealmJson { tag: "WJP", name: "西日本連合", color: [198, 88, 76] },
        RealmJson { tag: "KYU", name: "九州沖縄連合", color: [92, 164, 104] },
    ];
    let states = vec![
        StateJson { id: 1, name: "北海道", owner: "EJP", color: [110, 150, 210] },
        StateJson { id: 2, name: "東北", owner: "EJP", color: [130, 175, 195] },
        StateJson { id: 3, name: "関東", owner: "EJP", color: [95, 145, 205] },
        StateJson { id: 4, name: "中部", owner: "EJP", color: [115, 165, 180] },
        StateJson { id: 5, name: "近畿", owner: "WJP", color: [215, 120, 105] },
        StateJson { id: 6, name: "中国", owner: "WJP", color: [200, 135, 115] },
        StateJson { id: 7, name: "四国", owner: "WJP", color: [225, 150, 120] },
        StateJson { id: 8, name: "九州・沖縄", owner: "KYU", color: [120, 185, 130] },
    ];
    let provinces = ProvincesFileJson {
        sea_rgb: SEA_RGB,
        provinces: PREFECTURES
            .iter()
            .map(|p| ProvinceJson {
                id: p.id,
                name: p.name_ja,
                rgb: palette[p.id as usize],
                state_id: p.state_id,
            })
            .collect(),
    };

    let write_pretty = |filename: &str, content: String| -> Result<(), String> {
        let out_path = dir.join(filename);
        fs::write(&out_path, format!("{content}\n"))
            .map_err(|e| format!("Failed to write {}: {e}", out_path.display()))
    };

    write_pretty(
        "realms.json",
        serde_json::to_string_pretty(&realms).map_err(|e| e.to_string())?,
    )?;
    write_pretty(
        "states.json",
        serde_json::to_string_pretty(&states).map_err(|e| e.to_string())?,
    )?;
    write_pretty(
        "provinces.json",
        serde_json::to_string_pretty(&provinces).map_err(|e| e.to_string())?,
    )?;

    Ok(())
}

fn verify_output_png(
    png_path: &Path,
    palette: &[[u8; 3]; 48],
    expected_width: u32,
    expected_height: u32,
) -> Result<(), String> {
    let loaded = image::open(png_path)
        .map_err(|e| format!("Verification failed to reopen {}: {e}", png_path.display()))?
        .to_rgb8();

    if loaded.width() != expected_width || loaded.height() != expected_height {
        return Err(format!(
            "Resolution mismatch: expected {}x{}, got {}x{}",
            expected_width,
            expected_height,
            loaded.width(),
            loaded.height()
        ));
    }

    let mut rgb_to_id: HashMap<[u8; 3], u8> = HashMap::with_capacity(48);
    for (id, &rgb) in palette.iter().enumerate() {
        rgb_to_id.insert(rgb, id as u8);
    }

    let mut counts = [0usize; 48];
    let mut unknown_pixels = 0usize;

    for px in loaded.pixels() {
        if let Some(&id) = rgb_to_id.get(&px.0) {
            counts[id as usize] += 1;
        } else {
            unknown_pixels += 1;
        }
    }

    if unknown_pixels > 0 {
        return Err(format!(
            "Verification failed: found {unknown_pixels} pixels with unknown RGB colors"
        ));
    }

    let mut missing = Vec::new();
    let mut min_pref: Option<(u8, &'static str, usize)> = None;
    let mut max_pref: Option<(u8, &'static str, usize)> = None;
    let mut land_pixels = 0usize;

    for meta in &PREFECTURES {
        let count = counts[meta.id as usize];
        if count == 0 {
            missing.push(format!("{}:{}", meta.id, meta.name_ja));
        }
        land_pixels += count;
        if min_pref.is_none_or(|(_, _, c)| count < c) {
            min_pref = Some((meta.id, meta.name_ja, count));
        }
        if max_pref.is_none_or(|(_, _, c)| count > c) {
            max_pref = Some((meta.id, meta.name_ja, count));
        }
    }

    if !missing.is_empty() {
        return Err(format!(
            "Verification failed: {} prefectures have 0 pixels: {:?}",
            missing.len(),
            missing
        ));
    }

    let (min_id, min_name, min_cnt) = min_pref.unwrap();
    let (max_id, max_name, max_cnt) = max_pref.unwrap();
    println!("=== Verification Passed ===");
    println!(
        "Resolution: {}x{} (total {} pixels)",
        loaded.width(),
        loaded.height(),
        loaded.width() as usize * loaded.height() as usize
    );
    println!("Unknown color pixels: {unknown_pixels}");
    println!("Sea pixels: {} | Land pixels: {}", counts[0], land_pixels);
    println!("Rendered prefectures: 47 / 47");
    println!("Min province pixels: id={min_id} ({min_name}) = {min_cnt} px");
    println!("Max province pixels: id={max_id} ({max_name}) = {max_cnt} px");

    Ok(())
}

fn run_japan(cli: &Cli) -> Result<(), String> {
    let proj = Projection::new(cli)?;
    let palette = generate_palette()?;
    let polygons = load_polygons(&cli.input, &proj)?;

    println!(
        "Loaded {} polygons across 47 prefectures from {}",
        polygons.len(),
        cli.input.display()
    );

    let mut grid = rasterize_polygons(&polygons, &proj, cli.width, cli.height);
    let (removed_comps, removed_px) = filter_small_islands(
        &mut grid,
        cli.width as usize,
        cli.height as usize,
        cli.min_island_pixels,
    );
    println!(
        "Island filter (<{} px): absorbed {} isolated components ({} px) into sea",
        cli.min_island_pixels, removed_comps, removed_px
    );

    write_png(&cli.output_png, &grid, &palette, cli.width, cli.height)?;
    write_json_assets(&cli.output_data_dir, &palette)?;
    println!(
        "Wrote {} and JSON data in {}",
        cli.output_png.display(),
        cli.output_data_dir.display()
    );

    verify_output_png(&cli.output_png, &palette, cli.width, cli.height)?;
    Ok(())
}

fn run() -> Result<(), String> {
    let root = RootCli::parse();
    match root.command {
        Some(Commands::Japan(cli)) => run_japan(&cli),
        Some(Commands::Hoi4(args)) => {
            hoi4::run_hoi4(&args)?;
            Ok(())
        }
        None => run_japan(&root.japan),
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_is_unique_and_disjoint_from_sea() {
        let palette = generate_palette().expect("palette should generate without collisions");
        assert_eq!(palette[0], SEA_RGB);
        let set: HashSet<[u8; 3]> = palette.iter().copied().collect();
        assert_eq!(set.len(), 48);
    }

    #[test]
    fn rasterizer_respects_interior_ring_holes() {
        let proj = Projection {
            lon_min: 0.0,
            lat_max: 10.0,
            cos_lat: 1.0,
            scale: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            drawn_w: 10.0,
            drawn_h: 10.0,
        };
        let poly = ProjectedPolygon {
            province_id: 1,
            rings: vec![
                vec![(1.0, 1.0), (9.0, 1.0), (9.0, 9.0), (1.0, 9.0)],
                vec![(3.0, 3.0), (7.0, 3.0), (7.0, 7.0), (3.0, 7.0)],
            ],
            min_x: 1.0,
            max_x: 9.0,
            min_y: 1.0,
            max_y: 9.0,
        };
        let grid = rasterize_polygons(&[poly], &proj, 10, 10);
        // Inside exterior, outside hole
        assert_eq!(grid[2 * 10 + 2], 1);
        // Inside hole -> must be sea (0)
        assert_eq!(grid[5 * 10 + 5], 0);
        // Outside exterior
        assert_eq!(grid[0], 0);
    }

    #[test]
    fn island_filter_absorbs_small_islands_but_protects_largest() {
        let mut grid = vec![0u8; 10 * 10];
        // Prefecture 1: 4x4 main block (16 px) + 3 px tiny island
        for y in 0..4 {
            for x in 0..4 {
                grid[y * 10 + x] = 1;
            }
        }
        grid[8 * 10 + 8] = 1;
        grid[8 * 10 + 9] = 1;
        grid[9 * 10 + 8] = 1;

        // Prefecture 2: only one 3 px component (must be protected as largest!)
        grid[7] = 2;
        grid[8] = 2;
        grid[9] = 2;

        let (removed_comps, removed_px) = filter_small_islands(&mut grid, 10, 10, 8);
        assert_eq!(removed_comps, 1);
        assert_eq!(removed_px, 3);
        assert_eq!(grid[8 * 10 + 8], 0);
        assert_eq!(grid[7], 2);
        assert_eq!(grid[10 + 1], 1);
    }
}
