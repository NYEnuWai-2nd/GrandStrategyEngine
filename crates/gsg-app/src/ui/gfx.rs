//! シナリオ固有の表示用 PNG アセット (`<assets>/gfx/`) とアプリアイコンの読み込み・描画。
//!
//! 完全に表示専用であり、`gsg-core`・`data_hash`・`state_hash` には一切関わらない。
//! 画像ファイルが無いシナリオでも既存のベクター／単色アイコン表示へそのままフォールバックする。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Painter, Pos2, Rect, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Vec2,
};

use super::{theme, widgets};

/// シナリオのカラーアイコンを描いてよい最小の描画サイズ (px)。これ未満は単色ピクトグラムのみ。
pub const MIN_CONTENT_ICON_PX: f32 = 32.0;

const FULL_UV: Rect = Rect {
    min: Pos2::new(0.0, 0.0),
    max: Pos2::new(1.0, 1.0),
};

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
const APP_ICON_PNG: &[u8] = include_bytes!("../../assets/app_icon.png");

/// アセットディレクトリ (`<assets>/gfx/`) から読み込んだテクスチャ群 (`Arc` で軽量 `Clone`)。
#[derive(Clone, Default)]
pub struct ScenarioGfx(Arc<GfxMaps>);

#[derive(Default)]
struct GfxMaps {
    events: BTreeMap<String, TextureHandle>,
    flags: BTreeMap<String, TextureHandle>,
    terrains: BTreeMap<String, TextureHandle>,
    icons: BTreeMap<String, TextureHandle>,
}

impl ScenarioGfx {
    pub fn event(&self, id: &str) -> Option<&TextureHandle> {
        lookup(&self.0.events, id)
    }

    pub fn flag(&self, tag: &str) -> Option<&TextureHandle> {
        let key = tag.trim().to_ascii_uppercase();
        self.0.flags.get(&key)
    }

    pub fn terrain(&self, id: &str) -> Option<&TextureHandle> {
        lookup(&self.0.terrains, id)
    }

    pub fn icon(&self, name: &str) -> Option<&TextureHandle> {
        lookup(&self.0.icons, name)
    }

    /// 大きな内容表示 (政策カード・編成カードの挿絵など) 用にシナリオの色付きアイコンを返す。
    /// 描画サイズが [`MIN_CONTENT_ICON_PX`] 未満の場所 (トップバー・ボタン・行・ツールチップ) では
    /// 常に `None` を返し、呼び出し側は単色ピクトグラムを使う。
    #[allow(dead_code)] // 現状 32 px 以上の挿絵面が無いため未使用。モッダー向けに残す。
    pub fn content_icon(&self, name: &str, drawn_px: f32) -> Option<&TextureHandle> {
        if drawn_px < MIN_CONTENT_ICON_PX {
            return None;
        }
        self.icon(name)
    }

    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        (
            self.0.events.len(),
            self.0.flags.len(),
            self.0.terrains.len(),
            self.0.icons.len(),
        )
    }
}

fn lookup<'a>(map: &'a BTreeMap<String, TextureHandle>, id: &str) -> Option<&'a TextureHandle> {
    map.get(id).or_else(|| map.get(&id.to_ascii_lowercase()))
}

#[derive(Clone)]
struct CachedGfx {
    root: Option<PathBuf>,
    generation: u64,
    gfx: ScenarioGfx,
}

const GFX_DATA_KEY: &str = "gsg_scenario_gfx";

/// `root` / `generation` が変わったときだけ `<root>/gfx/{events,flags,terrains,icons}/*.png` を読み直す。
/// フォルダや画像が無くても失敗させず空のマップをキャッシュする。
pub fn sync_root(ctx: &egui::Context, root: Option<&Path>, generation: u64) {
    let id = egui::Id::unique(GFX_DATA_KEY);
    if let Some(cached) = ctx.data(|d| d.get_temp::<CachedGfx>(id)) {
        if cached.root.as_deref() == root && cached.generation == generation {
            return;
        }
    }
    let gfx = match root {
        Some(dir) => load_from_dir(ctx, dir, generation),
        None => ScenarioGfx::default(),
    };
    let next = CachedGfx {
        root: root.map(Path::to_path_buf),
        generation,
        gfx,
    };
    ctx.data_mut(|d| d.insert_temp(id, next));
}

/// 現在の `egui::Context` にキャッシュされた [`ScenarioGfx`] を返す。
pub fn current(ctx: &egui::Context) -> ScenarioGfx {
    let id = egui::Id::unique(GFX_DATA_KEY);
    ctx.data(|d| d.get_temp::<CachedGfx>(id))
        .map_or_else(ScenarioGfx::default, |c| c.gfx)
}

fn load_from_dir(ctx: &egui::Context, root: &Path, generation: u64) -> ScenarioGfx {
    let gfx_dir = root.join("gfx");
    let maps = GfxMaps {
        events: load_folder(ctx, &gfx_dir.join("events"), "event", generation, false),
        flags: load_folder(ctx, &gfx_dir.join("flags"), "flag", generation, true),
        terrains: load_folder(ctx, &gfx_dir.join("terrains"), "terrain", generation, false),
        icons: load_folder(ctx, &gfx_dir.join("icons"), "icon", generation, false),
    };
    ScenarioGfx(Arc::new(maps))
}

fn load_folder(
    ctx: &egui::Context,
    dir: &Path,
    kind: &str,
    generation: u64,
    uppercase_key: bool,
) -> BTreeMap<String, TextureHandle> {
    let Ok(rd) = gsg_core::vfs::list_dir(dir) else {
        return BTreeMap::new();
    };
    let mut paths: Vec<PathBuf> = rd
        .into_iter()
        .map(|e| e.path)
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        })
        .collect();
    paths.sort();

    let mut out = BTreeMap::new();
    for path in paths {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let key = if uppercase_key {
            stem.to_ascii_uppercase()
        } else {
            stem.to_ascii_lowercase()
        };
        let Ok(bytes) = gsg_core::vfs::read(&path) else {
            continue;
        };
        let Ok(dyn_img) = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png) else {
            continue;
        };
        let rgba = dyn_img.to_rgba8();
        let image = ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        );
        let tex_name = format!("gsg_gfx_{kind}_{key}_{generation}");
        let handle = ctx.load_texture(tex_name, image, TextureOptions::LINEAR);
        out.insert(key, handle);
    }
    out
}

/// 縦横比を保って中央クロップしながら `rect` 全面を埋めて描く (イベントバナー・地形パネル用)。
pub fn paint_cover(painter: &Painter, tex: &TextureHandle, rect: Rect, border: Option<Stroke>) {
    let r = widgets::snap_rect(rect);
    if r.width() <= 0.0 || r.height() <= 0.0 {
        return;
    }
    let tex_size = tex.resolution_vec2();
    let tex_aspect = (tex_size.x / tex_size.y.max(1.0)).max(0.01);
    let rect_aspect = (r.width() / r.height().max(1.0)).max(0.01);
    let uv = if tex_aspect > rect_aspect {
        let u_w = (rect_aspect / tex_aspect).clamp(0.0, 1.0);
        let u0 = (1.0 - u_w) * 0.5;
        Rect::from_min_max(Pos2::new(u0, 0.0), Pos2::new(1.0 - u0, 1.0))
    } else {
        let v_h = (tex_aspect / rect_aspect).clamp(0.0, 1.0);
        let v0 = (1.0 - v_h) * 0.5;
        Rect::from_min_max(Pos2::new(0.0, v0), Pos2::new(1.0, 1.0 - v0))
    };
    painter.image(tex.id(), r, uv, Color32::WHITE);
    if let Some(stroke) = border {
        painter.rect_stroke(r, CornerRadius::ZERO, stroke, StrokeKind::Inside);
    }
}

/// 縦横比を保って `rect` の内側に収めて中央描画する (透過アイコン用)。
pub fn paint_contain(painter: &Painter, tex: &TextureHandle, rect: Rect) {
    if let Some(fit) = contain_rect(tex, rect) {
        painter.image(tex.id(), fit, FULL_UV, Color32::WHITE);
    }
}

/// [`paint_contain`] が画像を描く矩形 (縦横比を保って `rect` に内接)。描けないときは `None`。
pub fn contain_rect(tex: &TextureHandle, rect: Rect) -> Option<Rect> {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return None;
    }
    let tex_size = tex.resolution_vec2();
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 {
        return None;
    }
    let scale = (rect.width() / tex_size.x).min(rect.height() / tex_size.y);
    Some(Rect::from_center_size(rect.center(), tex_size * scale))
}

/// 陣営旗を `rect` 内に描く。3:2 に近い横長枠 (`>= 1.35`) なら全面表示し、正方形枠 (`64×64` 等) では
/// カントンや端の紋章を切らないよう `#111111` 帯の縦中央に `3:2` 全体を描画する。
pub fn paint_flag_in_box(painter: &Painter, tex: &TextureHandle, rect: Rect) {
    let r = widgets::snap_rect(rect);
    if r.width() <= 0.0 || r.height() <= 0.0 {
        return;
    }
    if r.width() / r.height().max(1.0) >= 1.35 {
        painter.image(tex.id(), r, FULL_UV, Color32::WHITE);
        painter.rect_stroke(r, CornerRadius::ZERO, theme::BTN_STROKE, StrokeKind::Inside);
    } else {
        painter.rect_filled(r, CornerRadius::ZERO, theme::HEADER_BG);
        let w = r.width();
        let h = (w * 2.0 / 3.0).min(r.height());
        let inner = widgets::snap_rect(Rect::from_center_size(r.center(), Vec2::new(w, h)));
        painter.image(tex.id(), inner, FULL_UV, Color32::WHITE);
        painter.rect_stroke(r, CornerRadius::ZERO, theme::BTN_STROKE, StrokeKind::Inside);
    }
}

/// ウィンドウ用の埋め込みアプリアイコン (`256×256` RGBA PNG) をデコードして返す。
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn app_icon_data() -> Option<egui::IconData> {
    let dyn_img = image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png).ok()?;
    let rgba = dyn_img.to_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    Some(egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn app_icon_decodes_to_256x256_rgba() {
        let icon = app_icon_data().expect("app_icon.png must decode");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }

    #[test]
    fn loads_prototype_fictional_continent_and_legacy_fallback() {
        let ctx = egui::Context::default();

        let proto_dir = repo_root().join("assets/prototype");
        sync_root(&ctx, Some(&proto_dir), 0);
        let proto = current(&ctx);
        assert_eq!(proto.counts(), (2, 4, 0, 3));
        assert!(proto.event("homeland_defense").is_some());
        assert!(proto.event("war_weariness").is_some());
        assert!(proto.flag("ejp").is_some());
        assert!(proto.flag("KYU").is_some());
        assert!(proto.icon("unit_infantry").is_some());
        assert!(proto.icon("res_main").is_some());
        assert!(proto.icon("decision_policy").is_some());
        // 32 px 未満ではカラーアイコンを返さない (小さな UI はピクトグラムのみ)。
        assert!(proto.content_icon("res_main", 16.0).is_none());
        assert!(proto.content_icon("res_main", 31.9).is_none());
        assert!(proto.content_icon("res_main", 32.0).is_some());

        let fc_dir = repo_root().join("assets/examples/fictional_continent");
        sync_root(&ctx, Some(&fc_dir), 0);
        let fc = current(&ctx);
        assert_eq!(fc.counts(), (0, 3, 5, 5));
        assert!(fc.flag("ALD").is_some());
        assert!(fc.flag("BEL").is_some());
        assert!(fc.flag("KAR").is_some());
        for t in ["plains", "forest", "hills", "mountains", "marsh"] {
            assert!(fc.terrain(t).is_some(), "missing terrain {t}");
        }
        for i in ["unit_infantry", "unit_cavalry", "unit_artillery", "res_main", "res_iron"] {
            assert!(fc.icon(i).is_some(), "missing icon {i}");
        }

        // 日本 8 地方: 8 陣営ぶんの旗 (192×128) と、イベント・アイコンを読み込める。
        let jr_dir = repo_root().join("assets/japan_regions");
        sync_root(&ctx, Some(&jr_dir), 0);
        let jr = current(&ctx);
        assert_eq!(jr.counts(), (2, 8, 0, 3));
        for tag in ["HOK", "TOH", "KAN", "CHU", "KIN", "CHG", "SHK", "KYU"] {
            let flag = jr.flag(tag).unwrap_or_else(|| panic!("missing flag {tag}"));
            assert_eq!(flag.resolution(), [192, 128], "{tag} の旗は 192×128");
        }
        assert!(jr.flag("hok").is_some(), "タグの大小は問わない");
        assert!(jr.event("homeland_defense").is_some() && jr.event("war_weariness").is_some());
        for i in ["unit_infantry", "res_main", "decision_policy"] {
            assert!(jr.icon(i).is_some(), "missing icon {i}");
        }

        let legacy_dir = repo_root().join("assets");
        sync_root(&ctx, Some(&legacy_dir), 0);
        assert_eq!(current(&ctx).counts(), (0, 0, 0, 0));
    }
}
