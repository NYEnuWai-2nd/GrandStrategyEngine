use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use clap::Args;
use image::{DynamicImage, RgbImage};
use serde::Serialize;

use crate::{hsv_to_rgb, SEA_RGB};

/// HoI4 Mod のマップ・ステート・国・日本語ローカライゼーションを GrandStrategyEngine 形式へ変換する。
#[derive(Args, Debug)]
pub struct Hoi4Args {
    /// Input HoI4 provinces.bmp (24bpp RGB BMP)
    #[arg(long)]
    pub bmp: PathBuf,

    /// Input HoI4 definition.csv (id;r;g;b;type;coastal;terrain;continent)
    #[arg(long)]
    pub csv: PathBuf,

    /// Input HoI4 mod root directory (history/states, common/countries/colors.txt, localisation/japanese)
    #[arg(long)]
    pub mod_dir: PathBuf,

    /// Output asset directory (writes map/japan_provinces.png and data/*.json)
    #[arg(long, default_value = "local_maps/hoi4_mod")]
    pub out_dir: PathBuf,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CsvKind {
    Land,
    Sea,
    Lake,
}

impl CsvKind {
    fn as_str(self) -> &'static str {
        match self {
            CsvKind::Land => "land",
            CsvKind::Sea => "sea",
            CsvKind::Lake => "lake",
        }
    }
}

#[derive(Clone, Debug)]
struct CsvProvince {
    id: u32,
    rgb: [u8; 3],
    kind: CsvKind,
    terrain: String,
}

#[derive(Clone, Debug)]
struct Hoi4State {
    id: u32,
    name_key: String,
    owner: String,
    provinces: Vec<u32>,
    impassable: bool,
}

#[derive(Serialize)]
struct RealmOut {
    tag: String,
    name: String,
    color: [u8; 3],
}

#[derive(Serialize)]
struct StateOut {
    id: u16,
    name: String,
    owner: String,
    color: [u8; 3],
}

#[derive(Serialize)]
struct ProvinceOut {
    id: u16,
    name: String,
    rgb: [u8; 3],
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    state_id: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    controller: Option<String>,
}

#[derive(Serialize)]
struct ProvincesFileOut {
    sea_rgb: [u8; 3],
    wrap_x: bool,
    wrap_y: bool,
    provinces: Vec<ProvinceOut>,
}

#[derive(Serialize)]
struct AdjacencyOut {
    from: u16,
    to: u16,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    through: Option<u16>,
}

/// 変換結果のサマリ件数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConvertStats {
    pub width: u32,
    pub height: u32,
    pub land_provinces: usize,
    pub sea_provinces: usize,
    pub lake_provinces: usize,
    pub impassable_provinces: usize,
    pub states: usize,
    pub realms: usize,
    pub straits: usize,
    pub blocked: usize,
    pub canals: usize,
    pub skipped_adjacencies: usize,
}

fn strip_utf8_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

/// `#` 以降のコメントを除去する (二重引用符内の `#` は保持)。
fn strip_hash_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let mut in_quotes = false;
        let mut cut = line.len();
        for (idx, ch) in line.char_indices() {
            match ch {
                '"' => in_quotes = !in_quotes,
                '#' if !in_quotes => {
                    cut = idx;
                    break;
                }
                _ => {}
            }
        }
        out.push_str(&line[..cut]);
        out.push('\n');
    }
    out
}

fn parse_definition_csv(path: &Path) -> Result<Vec<CsvProvince>, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read CSV {}: {e}", path.display()))?;
    let mut rows = Vec::new();
    let mut seen_rgb = HashSet::new();
    for (line_no, raw_line) in strip_utf8_bom(&raw).lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split(';').collect();
        if parts.len() < 7 {
            return Err(format!(
                "{}:{}: expected at least 7 ';'-separated fields, got {}",
                path.display(),
                line_no + 1,
                parts.len()
            ));
        }
        let id: u32 = parts[0]
            .trim()
            .parse()
            .map_err(|e| format!("{}:{}: invalid id: {e}", path.display(), line_no + 1))?;
        if id == 0 {
            continue;
        }
        let parse_u8 = |idx: usize| -> Result<u8, String> {
            parts[idx]
                .trim()
                .parse::<u8>()
                .map_err(|e| format!("{}:{}: invalid rgb byte: {e}", path.display(), line_no + 1))
        };
        let rgb = [parse_u8(1)?, parse_u8(2)?, parse_u8(3)?];
        if rgb == SEA_RGB {
            return Err(format!(
                "{}:{}: province {id} uses reserved sea_rgb {SEA_RGB:?}",
                path.display(),
                line_no + 1
            ));
        }
        if !seen_rgb.insert(rgb) {
            return Err(format!(
                "{}:{}: duplicate RGB {rgb:?} for province {id}",
                path.display(),
                line_no + 1
            ));
        }
        let kind = match parts[4].trim().to_ascii_lowercase().as_str() {
            "land" => CsvKind::Land,
            "sea" => CsvKind::Sea,
            "lake" => CsvKind::Lake,
            other => {
                return Err(format!(
                    "{}:{}: unsupported province type `{other}`",
                    path.display(),
                    line_no + 1
                ));
            }
        };
        let terrain = parts[6].trim().to_string();
        rows.push(CsvProvince {
            id,
            rgb,
            kind,
            terrain,
        });
    }
    rows.sort_by_key(|r| r.id);
    Ok(rows)
}

fn collect_yml_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read dir {}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_yml_files(&path, out)?;
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("yml"))
        {
            out.push(path);
        }
    }
    Ok(())
}

fn parse_japanese_localisation(loc_dir: &Path) -> Result<HashMap<String, String>, String> {
    let mut files = Vec::new();
    collect_yml_files(loc_dir, &mut files)?;
    let mut map = HashMap::new();
    for path in files {
        let bytes = fs::read(&path)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        let text = String::from_utf8_lossy(&bytes);
        for raw_line in strip_utf8_bom(&text).lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((lhs, rhs)) = line.split_once(':') else {
                continue;
            };
            let key = lhs.trim();
            if key.is_empty() || key.contains(char::is_whitespace) {
                continue;
            }
            // Optional version digit right after `:`, then quoted value `"..."`.
            let Some(q_start) = rhs.find('"') else {
                continue;
            };
            let prefix = rhs[..q_start].trim();
            if !prefix.is_empty() && !prefix.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let rest = &rhs[q_start + 1..];
            if let Some(q_end) = rest.rfind('"') {
                let value = rest[..q_end].replace("\\\"", "\"").replace("\\n", " ");
                map.insert(key.to_string(), value);
            }
        }
    }
    Ok(map)
}

/// Paradox スクリプトのトークン読み取り用簡易カーソル (`{`, `}`, `=`, `"..."`, word)。
fn tokenize_paradox(text: &str) -> Vec<String> {
    let clean = strip_hash_comments(text);
    let mut tokens = Vec::new();
    let bytes = clean.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'{' || b == b'}' || b == b'=' {
            tokens.push((b as char).to_string());
            i += 1;
            continue;
        }
        if b == b'"' {
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            tokens.push(clean[start..i].to_string());
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'{' | b'}' | b'=')
        {
            i += 1;
        }
        tokens.push(clean[start..i].to_string());
    }
    tokens
}

/// `{ ... }` ブロックの閉じ括弧の次インデックスを返す。`open_idx` は `{` の位置。
fn block_end(tokens: &[String], open_idx: usize) -> usize {
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate().skip(open_idx) {
        if tok == "{" {
            depth += 1;
        } else if tok == "}" {
            depth -= 1;
            if depth == 0 {
                return idx + 1;
            }
        }
    }
    tokens.len()
}

fn parse_rgb_triplet(tokens: &[String]) -> Option<[u8; 3]> {
    if tokens.len() < 3 {
        return None;
    }
    let r: u8 = tokens[0].parse().ok()?;
    let g: u8 = tokens[1].parse().ok()?;
    let b: u8 = tokens[2].parse().ok()?;
    Some([r, g, b])
}

fn parse_hsv_triplet(tokens: &[String]) -> Option<[u8; 3]> {
    if tokens.len() < 3 {
        return None;
    }
    let h: f64 = tokens[0].parse().ok()?;
    let s: f64 = tokens[1].parse().ok()?;
    let v: f64 = tokens[2].parse().ok()?;
    // HoI4 HSV hue can be 0..1 or 0..360.
    let h_deg = if h <= 1.0 { h * 360.0 } else { h };
    Some(hsv_to_rgb(h_deg, s.clamp(0.0, 1.0), v.clamp(0.0, 1.0)))
}

fn parse_country_colors(path: &Path) -> Result<HashMap<String, [u8; 3]>, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let tokens = tokenize_paradox(strip_utf8_bom(&raw));
    let mut out = HashMap::new();
    let mut i = 0;
    while i + 3 < tokens.len() {
        let tag = &tokens[i];
        if tokens[i + 1] == "=" && tokens[i + 2] == "{" {
            let end = block_end(&tokens, i + 2);
            let body = &tokens[i + 3..end.saturating_sub(1)];
            let mut j = 0;
            while j + 2 < body.len() {
                if body[j] == "color" && body[j + 1] == "=" {
                    if body[j + 2] == "rgb" && j + 7 < body.len() && body[j + 3] == "{" {
                        if let Some(rgb) = parse_rgb_triplet(&body[j + 4..j + 7]) {
                            out.insert(tag.to_ascii_uppercase(), rgb);
                            break;
                        }
                    } else if body[j + 2] == "hsv" && j + 7 < body.len() && body[j + 3] == "{" {
                        if let Some(rgb) = parse_hsv_triplet(&body[j + 4..j + 7]) {
                            out.insert(tag.to_ascii_uppercase(), rgb);
                            break;
                        }
                    } else if body[j + 2] == "{" && j + 6 < body.len() {
                        if let Some(rgb) = parse_rgb_triplet(&body[j + 3..j + 6]) {
                            out.insert(tag.to_ascii_uppercase(), rgb);
                            break;
                        }
                    }
                }
                j += 1;
            }
            i = end;
        } else {
            i += 1;
        }
    }
    Ok(out)
}

fn parse_state_file(path: &Path) -> Result<Option<Hoi4State>, String> {
    let bytes =
        fs::read(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let tokens = tokenize_paradox(strip_utf8_bom(&text));
    if tokens.is_empty() {
        return Ok(None);
    }

    // Locate `state = { ... }`.
    let mut idx = 0;
    while idx + 2 < tokens.len() && !(tokens[idx] == "state" && tokens[idx + 1] == "=" && tokens[idx + 2] == "{") {
        idx += 1;
    }
    if idx + 2 >= tokens.len() {
        return Ok(None);
    }
    let end = block_end(&tokens, idx + 2);
    let body = &tokens[idx + 3..end.saturating_sub(1)];

    let mut id: Option<u32> = None;
    let mut name_key = String::new();
    let mut owner: Option<String> = None;
    let mut provinces = Vec::new();
    let mut impassable = false;

    let mut i = 0;
    let mut depth = 0usize;
    while i < body.len() {
        if body[i] == "{" {
            depth += 1;
            i += 1;
            continue;
        }
        if body[i] == "}" {
            depth = depth.saturating_sub(1);
            i += 1;
            continue;
        }
        if depth == 0 && i + 2 < body.len() && body[i + 1] == "=" {
            match body[i].as_str() {
                "id" => {
                    id = body[i + 2].parse().ok();
                    i += 3;
                    continue;
                }
                "name" => {
                    name_key = body[i + 2].clone();
                    i += 3;
                    continue;
                }
                "impassable" => {
                    impassable = body[i + 2].eq_ignore_ascii_case("yes");
                    i += 3;
                    continue;
                }
                "provinces" if body[i + 2] == "{" => {
                    let b_end = block_end(body, i + 2);
                    for tok in &body[i + 3..b_end.saturating_sub(1)] {
                        if let Ok(pid) = tok.parse::<u32>() {
                            provinces.push(pid);
                        }
                    }
                    i = b_end;
                    continue;
                }
                "history" if body[i + 2] == "{" => {
                    let h_end = block_end(body, i + 2);
                    let hist = &body[i + 3..h_end.saturating_sub(1)];
                    let mut h = 0;
                    let mut h_depth = 0usize;
                    while h < hist.len() {
                        if hist[h] == "{" {
                            h_depth += 1;
                            h += 1;
                            continue;
                        }
                        if hist[h] == "}" {
                            h_depth = h_depth.saturating_sub(1);
                            h += 1;
                            continue;
                        }
                        if h_depth == 0 && h + 2 < hist.len() && hist[h] == "owner" && hist[h + 1] == "=" {
                            owner = Some(hist[h + 2].to_ascii_uppercase());
                            h += 3;
                            continue;
                        }
                        h += 1;
                    }
                    i = h_end;
                    continue;
                }
                _ => {}
            }
        }
        i += 1;
    }

    let Some(id) = id else {
        return Ok(None);
    };
    let owner = owner.ok_or_else(|| format!("{}: state {id} has no owner", path.display()))?;
    Ok(Some(Hoi4State {
        id,
        name_key,
        owner,
        provinces,
        impassable,
    }))
}

fn parse_states(states_dir: &Path) -> Result<Vec<Hoi4State>, String> {
    let mut files: Vec<PathBuf> = fs::read_dir(states_dir)
        .map_err(|e| format!("Failed to read states dir {}: {e}", states_dir.display()))?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")))
        .collect();
    files.sort();

    let mut states = Vec::new();
    for path in files {
        if let Some(st) = parse_state_file(&path)? {
            states.push(st);
        }
    }
    states.sort_by_key(|s| s.id);
    Ok(states)
}

fn load_bmp_rgb(path: &Path, csv_rows: &[CsvProvince]) -> Result<(RgbImage, HashSet<u32>), String> {
    let img = image::open(path)
        .map_err(|e| format!("Failed to open BMP {}: {e}", path.display()))?;
    let rgb = match img {
        DynamicImage::ImageRgb8(buf) => buf,
        other => other.to_rgb8(),
    };
    let rgb_to_id: HashMap<[u8; 3], u32> = csv_rows.iter().map(|r| (r.rgb, r.id)).collect();
    let mut seen = HashSet::with_capacity(csv_rows.len());
    let w = rgb.width() as usize;
    let mut last: Option<([u8; 3], u32)> = None;
    for (idx, px) in rgb.pixels().enumerate() {
        let color = px.0;
        let id = match last {
            Some((c, id)) if c == color => id,
            _ => match rgb_to_id.get(&color) {
                Some(&id) => id,
                None => {
                    return Err(format!(
                        "{}: unknown color {:?} at ({}, {})",
                        path.display(),
                        color,
                        idx % w,
                        idx / w
                    ));
                }
            },
        };
        last = Some((color, id));
        seen.insert(id);
    }
    Ok((rgb, seen))
}

fn fallback_color(index: usize, sat: f64, val: f64) -> [u8; 3] {
    const GOLDEN_ANGLE: f64 = 137.507_764_050_037_85;
    let hue = (index as f64 * GOLDEN_ANGLE) % 360.0;
    hsv_to_rgb(hue, sat, val)
}

struct AdjacenciesParsed {
    entries: Vec<AdjacencyOut>,
    straits: usize,
    blocked: usize,
    canals: usize,
    skipped: usize,
}

fn parse_adjacencies_csv(
    path: &Path,
    hoi4_to_gsg: &HashMap<u32, (u16, CsvKind)>,
) -> Result<AdjacenciesParsed, String> {
    let bytes =
        fs::read(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let raw = String::from_utf8_lossy(&bytes);
    let mut out = AdjacenciesParsed {
        entries: Vec::new(),
        straits: 0,
        blocked: 0,
        canals: 0,
        skipped: 0,
    };
    let mut seen_pairs: HashSet<(u16, u16)> = HashSet::new();

    for (line_no, raw_line) in strip_utf8_bom(&raw).lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split(';').collect();
        let from_str = parts[0].trim();
        if from_str.eq_ignore_ascii_case("from") || from_str == "-1" {
            continue;
        }
        if parts.len() < 4 {
            return Err(format!(
                "{}:{}: expected at least 4 ';'-separated fields, got {}",
                path.display(),
                line_no + 1,
                parts.len()
            ));
        }

        let kind = match parts[2].trim().to_ascii_lowercase().as_str() {
            "sea" | "" => "strait",
            "impassable" => "blocked",
            "canal" => "canal",
            _ => {
                out.skipped += 1;
                continue;
            }
        };

        let (Ok(from_hoi4), Ok(to_hoi4)) = (from_str.parse::<u32>(), parts[1].trim().parse::<u32>())
        else {
            out.skipped += 1;
            continue;
        };
        let (Some(&(from_gsg, _)), Some(&(to_gsg, _))) =
            (hoi4_to_gsg.get(&from_hoi4), hoi4_to_gsg.get(&to_hoi4))
        else {
            out.skipped += 1;
            continue;
        };
        if from_gsg == to_gsg {
            out.skipped += 1;
            continue;
        }
        let pair = (from_gsg.min(to_gsg), from_gsg.max(to_gsg));
        if !seen_pairs.insert(pair) {
            out.skipped += 1;
            continue;
        }

        let through_str = parts[3].trim();
        let through = if kind == "blocked" || through_str.is_empty() || through_str == "-1" {
            None
        } else if let Ok(through_hoi4) = through_str.parse::<u32>() {
            match hoi4_to_gsg.get(&through_hoi4) {
                // `gsg-core` の `through` は海峡が横切る海・湖プロヴィンスのみを許容する。
                Some(&(through_gsg, CsvKind::Sea | CsvKind::Lake)) => Some(through_gsg),
                _ => None,
            }
        } else {
            None
        };

        match kind {
            "strait" => out.straits += 1,
            "blocked" => out.blocked += 1,
            "canal" => out.canals += 1,
            _ => unreachable!(),
        }
        out.entries.push(AdjacencyOut {
            from: from_gsg,
            to: to_gsg,
            kind,
            through,
        });
    }
    Ok(out)
}

pub fn run_hoi4(args: &Hoi4Args) -> Result<ConvertStats, String> {
    let csv_rows = parse_definition_csv(&args.csv)?;
    let (bmp_rgb, seen_csv_ids) = load_bmp_rgb(&args.bmp, &csv_rows)?;
    let states_raw = parse_states(&args.mod_dir.join("history").join("states"))?;
    let country_colors =
        parse_country_colors(&args.mod_dir.join("common").join("countries").join("colors.txt"))?;
    let loc = parse_japanese_localisation(&args.mod_dir.join("localisation").join("japanese"))?;

    // Map HoI4 province ID -> GSG sequential StateId (1..=S).
    let mut state_id_map: HashMap<u32, u16> = HashMap::new();
    let mut prov_to_state: HashMap<u32, u16> = HashMap::new();
    let mut impassable_states: HashSet<u16> = HashSet::new();
    let mut owner_tags: BTreeSet<String> = BTreeSet::new();

    if states_raw.len() > usize::from(u16::MAX) {
        return Err(format!("Too many states: {}", states_raw.len()));
    }

    let mut states_out = Vec::with_capacity(states_raw.len());
    for (idx, st) in states_raw.iter().enumerate() {
        let gsg_id = (idx + 1) as u16;
        state_id_map.insert(st.id, gsg_id);
        if st.impassable {
            impassable_states.insert(gsg_id);
        }
        owner_tags.insert(st.owner.clone());
        for &pid in &st.provinces {
            prov_to_state.insert(pid, gsg_id);
        }
        let name = loc
            .get(&st.name_key)
            .cloned()
            .unwrap_or_else(|| st.name_key.clone());
        states_out.push(StateOut {
            id: gsg_id,
            name,
            owner: st.owner.clone(),
            color: fallback_color(idx, 0.45, 0.82),
        });
    }

    let realms_out: Vec<RealmOut> = owner_tags
        .iter()
        .enumerate()
        .map(|(idx, tag)| {
            let name = loc.get(tag).cloned().unwrap_or_else(|| tag.clone());
            let color = country_colors
                .get(tag)
                .copied()
                .unwrap_or_else(|| fallback_color(idx, 0.65, 0.85));
            RealmOut {
                tag: tag.clone(),
                name,
                color,
            }
        })
        .collect();

    // Active provinces appearing in BMP, sorted by HoI4 ID and numbered 1..=P.
    let active_rows: Vec<&CsvProvince> = csv_rows
        .iter()
        .filter(|r| seen_csv_ids.contains(&r.id))
        .collect();
    if active_rows.len() > usize::from(u16::MAX) {
        return Err(format!(
            "Too many active provinces: {} (max 65535)",
            active_rows.len()
        ));
    }

    let mut land_count = 0usize;
    let mut sea_count = 0usize;
    let mut lake_count = 0usize;
    let mut impassable_count = 0usize;
    let mut provinces_out = Vec::with_capacity(active_rows.len());
    let mut hoi4_to_gsg: HashMap<u32, (u16, CsvKind)> = HashMap::with_capacity(active_rows.len());

    for (idx, row) in active_rows.iter().enumerate() {
        let gsg_id = (idx + 1) as u16;
        hoi4_to_gsg.insert(row.id, (gsg_id, row.kind));
        let (kind_str, state_id, name) = match row.kind {
            CsvKind::Land => {
                let sid = prov_to_state.get(&row.id).copied().ok_or_else(|| {
                    format!(
                        "Land province {} ({}) has no owning state in history/states",
                        row.id, row.terrain
                    )
                })?;
                if impassable_states.contains(&sid) {
                    impassable_count += 1;
                    (
                        "impassable",
                        Some(sid),
                        format!("通行不可 #{} ({})", row.id, row.terrain),
                    )
                } else {
                    land_count += 1;
                    (
                        row.kind.as_str(),
                        Some(sid),
                        format!("Prov #{} ({})", row.id, row.terrain),
                    )
                }
            }
            CsvKind::Sea => {
                sea_count += 1;
                (
                    row.kind.as_str(),
                    None,
                    format!("海域 #{} ({})", row.id, row.terrain),
                )
            }
            CsvKind::Lake => {
                lake_count += 1;
                (
                    row.kind.as_str(),
                    None,
                    format!("湖 #{} ({})", row.id, row.terrain),
                )
            }
        };
        provinces_out.push(ProvinceOut {
            id: gsg_id,
            name,
            rgb: row.rgb,
            kind: kind_str,
            state_id,
            controller: None,
        });
    }

    let adj_csv_path = args.mod_dir.join("map").join("adjacencies.csv");
    let adj_parsed = if adj_csv_path.is_file() {
        Some(parse_adjacencies_csv(&adj_csv_path, &hoi4_to_gsg)?)
    } else {
        None
    };

    let data_dir = args.out_dir.join("data");
    let map_dir = args.out_dir.join("map");
    fs::create_dir_all(&data_dir)
        .map_err(|e| format!("Failed to create {}: {e}", data_dir.display()))?;
    fs::create_dir_all(&map_dir)
        .map_err(|e| format!("Failed to create {}: {e}", map_dir.display()))?;

    let png_path = map_dir.join("japan_provinces.png");
    bmp_rgb
        .save(&png_path)
        .map_err(|e| format!("Failed to save {}: {e}", png_path.display()))?;

    let write_json = |filename: &str, content: String| -> Result<(), String> {
        let p = data_dir.join(filename);
        fs::write(&p, format!("{content}\n"))
            .map_err(|e| format!("Failed to write {}: {e}", p.display()))
    };

    write_json(
        "realms.json",
        serde_json::to_string_pretty(&realms_out).map_err(|e| e.to_string())?,
    )?;
    write_json(
        "states.json",
        serde_json::to_string_pretty(&states_out).map_err(|e| e.to_string())?,
    )?;
    let provinces_file = ProvincesFileOut {
        sea_rgb: SEA_RGB,
        wrap_x: true,
        wrap_y: false,
        provinces: provinces_out,
    };
    write_json(
        "provinces.json",
        serde_json::to_string_pretty(&provinces_file).map_err(|e| e.to_string())?,
    )?;
    let (straits, blocked, canals, skipped_adjacencies) = match adj_parsed {
        Some(parsed) => {
            write_json(
                "adjacencies.json",
                serde_json::to_string_pretty(&parsed.entries).map_err(|e| e.to_string())?,
            )?;
            (parsed.straits, parsed.blocked, parsed.canals, parsed.skipped)
        }
        None => {
            let stale_adj = data_dir.join("adjacencies.json");
            if stale_adj.exists() {
                let _ = fs::remove_file(&stale_adj);
            }
            (0, 0, 0, 0)
        }
    };

    // Remove legacy countries.json if present so realms.json is clean.
    let legacy_countries = data_dir.join("countries.json");
    if legacy_countries.exists() {
        let _ = fs::remove_file(&legacy_countries);
    }

    // Also remove stale empty map_dir cache if needed; write_json succeeded.
    let stats = ConvertStats {
        width: bmp_rgb.width(),
        height: bmp_rgb.height(),
        land_provinces: land_count,
        sea_provinces: sea_count,
        lake_provinces: lake_count,
        impassable_provinces: impassable_count,
        states: states_out.len(),
        realms: realms_out.len(),
        straits,
        blocked,
        canals,
        skipped_adjacencies,
    };

    println!(
        "HoI4 conversion complete -> {} ({}x{}): land={}, sea={}, lake={}, impassable={}, states={}, realms={}, straits={}, blocked={}, canals={}, skipped_adjacencies={}",
        args.out_dir.display(),
        stats.width,
        stats.height,
        stats.land_provinces,
        stats.sea_provinces,
        stats.lake_provinces,
        stats.impassable_provinces,
        stats.states,
        stats.realms,
        stats.straits,
        stats.blocked,
        stats.canals,
        stats.skipped_adjacencies
    );
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);

    impl std::ops::Deref for TempDir {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for TempDir {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(name: &str) -> TempDir {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("gsg_mapgen_{name}_{}_{}", std::process::id(), n));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    #[test]
    fn converts_synthetic_hoi4_mod_with_land_sea_and_lake() {
        let root = temp_dir("hoi4");
        let mod_dir = root.join("mod");
        fs::create_dir_all(mod_dir.join("history/states")).unwrap();
        fs::create_dir_all(mod_dir.join("common/countries")).unwrap();
        fs::create_dir_all(mod_dir.join("localisation/japanese")).unwrap();
        fs::create_dir_all(mod_dir.join("map")).unwrap();

        // HoI4 ID 10, 20, 30, 40, 50 (非連番) + BMP に出ない 999 -> GSG 1..=5 に付け替え。
        fs::write(
            root.join("definition.csv"),
            "0;0;0;0;land;false;unknown;0\n\
             10;10;20;30;land;true;plains;1\n\
             20;40;50;60;sea;false;ocean;0\n\
             30;70;80;90;lake;false;lakes;1\n\
             40;100;110;120;land;false;desert;1\n\
             50;130;140;150;land;true;hills;1\n\
             999;200;200;200;land;false;plains;1\n",
        )
        .unwrap();

        let mut bmp = RgbImage::new(5, 1);
        bmp.put_pixel(0, 0, Rgb([10, 20, 30]));   // HoI4 10 -> GSG 1 (land)
        bmp.put_pixel(1, 0, Rgb([40, 50, 60]));   // HoI4 20 -> GSG 2 (sea)
        bmp.put_pixel(2, 0, Rgb([70, 80, 90]));   // HoI4 30 -> GSG 3 (lake)
        bmp.put_pixel(3, 0, Rgb([100, 110, 120])); // HoI4 40 -> GSG 4 (impassable)
        bmp.put_pixel(4, 0, Rgb([130, 140, 150])); // HoI4 50 -> GSG 5 (land)
        bmp.save(root.join("provinces.bmp")).unwrap();

        fs::write(
            mod_dir.join("history/states/1-Test.txt"),
            "state = {\n  id = 1\n  name = \"STATE_1\"\n  history = { owner = AAA }\n  provinces = { 10 50 }\n}\n",
        )
        .unwrap();
        // impassable = yes の州 (所有国 AAA は維持され、プロヴィンス種別は impassable)。
        fs::write(
            mod_dir.join("history/states/2-Wasteland.txt"),
            "state = {\n  id = 2\n  name = \"STATE_2\"\n  impassable = yes\n  history = { owner = AAA }\n  provinces = { 40 }\n}\n",
        )
        .unwrap();
        // Commented-out state file should be ignored cleanly.
        fs::write(
            mod_dir.join("history/states/3-Commented.txt"),
            "# state = { id = 3 name = \"STATE_3\" }\n",
        )
        .unwrap();
        fs::write(
            mod_dir.join("common/countries/colors.txt"),
            "AAA = {\n  color = rgb { 200 10 20 }\n}\n",
        )
        .unwrap();
        fs::write(
            mod_dir.join("localisation/japanese/test_l_japanese.yml"),
            "\u{feff}l_japanese:\n AAA:0 \"アルファ\"\n STATE_1: \"第一州\"\n",
        )
        .unwrap();
        // adjacencies.csv: BOM、4 種 Type、-1 Through、重複/自己参照/未存在/未知 Type のスキップ、終端 -1 行、末尾空行。
        fs::write(
            mod_dir.join("map/adjacencies.csv"),
            "\u{feff}From;To;Type;Through;start_x;start_y;stop_x;stop_y;adjacency_rule_name;Comment\n\
             10;50;sea;20;-1;-1;-1;-1;;sea strait\n\
             20;30;;-1;-1;-1;-1;-1;NAMED_STRAIT;named strait\n\
             40;50;impassable;-1;-1;-1;-1;-1;;blocked\n\
             10;40;canal;-1;-1;-1;-1;-1;;canal\n\
             50;10;sea;20;-1;-1;-1;-1;;duplicate pair -> skip\n\
             10;10;sea;20;-1;-1;-1;-1;;self -> skip\n\
             10;999;sea;20;-1;-1;-1;-1;;missing in BMP -> skip\n\
             10;20;river;-1;-1;-1;-1;-1;;unknown type -> skip\n\
             -1;-1;;-1;-1;-1;-1;-1;-1\n\n",
        )
        .unwrap();

        let out_dir = root.join("out");
        let stats = run_hoi4(&Hoi4Args {
            bmp: root.join("provinces.bmp"),
            csv: root.join("definition.csv"),
            mod_dir,
            out_dir: out_dir.clone(),
        })
        .unwrap();

        assert_eq!(stats.land_provinces, 2);
        assert_eq!(stats.sea_provinces, 1);
        assert_eq!(stats.lake_provinces, 1);
        assert_eq!(stats.impassable_provinces, 1);
        assert_eq!(stats.states, 2);
        assert_eq!(stats.realms, 1);
        assert_eq!(stats.straits, 2);
        assert_eq!(stats.blocked, 1);
        assert_eq!(stats.canals, 1);
        assert_eq!(stats.skipped_adjacencies, 4);

        let realms = fs::read_to_string(out_dir.join("data/realms.json")).unwrap();
        assert!(realms.contains("アルファ") && realms.contains("200"));
        let states = fs::read_to_string(out_dir.join("data/states.json")).unwrap();
        assert!(states.contains("第一州"));
        let provs: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out_dir.join("data/provinces.json")).unwrap())
                .unwrap();
        assert_eq!(provs["wrap_x"], true);
        assert_eq!(provs["provinces"][0]["kind"], "land");
        assert_eq!(provs["provinces"][0]["state_id"], 1);
        assert_eq!(provs["provinces"][1]["kind"], "sea");
        assert!(provs["provinces"][1].get("state_id").is_none());
        assert_eq!(provs["provinces"][2]["kind"], "lake");
        assert!(provs["provinces"][2].get("state_id").is_none());
        assert_eq!(provs["provinces"][3]["kind"], "impassable");
        assert_eq!(provs["provinces"][3]["state_id"], 2);
        assert!(provs["provinces"][3].get("controller").is_none());
        assert_eq!(provs["provinces"][4]["kind"], "land");
        assert_eq!(provs["provinces"][4]["state_id"], 1);

        let adj: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out_dir.join("data/adjacencies.json")).unwrap())
                .unwrap();
        let arr = adj.as_array().unwrap();
        assert_eq!(arr.len(), 4);
        assert_eq!(arr[0]["from"], 1);
        assert_eq!(arr[0]["to"], 5);
        assert_eq!(arr[0]["kind"], "strait");
        assert_eq!(arr[0]["through"], 2);
        assert_eq!(arr[1]["from"], 2);
        assert_eq!(arr[1]["to"], 3);
        assert_eq!(arr[1]["kind"], "strait");
        assert!(arr[1].get("through").is_none());
        assert_eq!(arr[2]["from"], 4);
        assert_eq!(arr[2]["to"], 5);
        assert_eq!(arr[2]["kind"], "blocked");
        assert_eq!(arr[3]["from"], 1);
        assert_eq!(arr[3]["to"], 4);
        assert_eq!(arr[3]["kind"], "canal");
        assert!(out_dir.join("map/japan_provinces.png").is_file());
    }
}
