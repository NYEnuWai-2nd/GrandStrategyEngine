//! エンジンのブランド (Step 3): 六角形マークの埋め込みテクスチャ。
//!
//! 使ってよいのは「外側の表紙」だけ: 起動ランチャー (陣営選択)・結果共有カード・アイコン・Web ローディング・README。
//! 対局中のプレイ HUD には置かない (シナリオの世界観に主役を譲る)。
//!
//! 画像は `tools/gen_brand.py` が SVG と同じ幾何から書き出した透過 PNG (国境のスリットは本物の透過抜き。
//! 地図が透けて見える)。実行時に SVG は描かず、`include_bytes!` で埋めて 1 回だけテクスチャにする。

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions};

/// 透過六角形マーク (Light 版: 墨の本体・朱色の首都・白い★)。192×192。
const MARK_PNG: &[u8] = include_bytes!("../../assets/brand/gse_mark_light_192.png");

const FULL_UV: Rect = Rect { min: Pos2::new(0.0, 0.0), max: Pos2::new(1.0, 1.0) };

/// 埋め込み PNG のテクスチャ (`Arc` 共有のため軽量 `Clone`)。
#[derive(Clone)]
pub struct BrandTextures {
    mark: TextureHandle,
}

impl BrandTextures {
    #[cfg(test)]
    pub fn mark_id(&self) -> egui::TextureId {
        self.mark.id()
    }
}

fn decode(bytes: &[u8]) -> Option<ColorImage> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

const DATA_KEY: &str = "gsg_brand_textures";

/// `egui::Context` にキャッシュしたブランドのテクスチャ (初回だけ読む。壊れた埋め込みなら `None`)。
pub fn textures(ctx: &egui::Context) -> Option<BrandTextures> {
    let id = egui::Id::unique(DATA_KEY);
    if let Some(cached) = ctx.data(|d| d.get_temp::<BrandTextures>(id)) {
        return Some(cached);
    }
    let mark = decode(MARK_PNG)?;
    let mark = ctx.load_texture("gsg_brand_mark", mark, TextureOptions::LINEAR);
    let loaded = BrandTextures { mark };
    ctx.data_mut(|d| d.insert_temp(id, loaded.clone()));
    Some(loaded)
}

/// 正方形の `rect` にマークを描く (色は PNG のまま)。
pub fn paint_mark(painter: &egui::Painter, tex: &BrandTextures, rect: Rect) {
    painter.image(tex.mark.id(), rect, FULL_UV, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha_at(img: &ColorImage, x: usize, y: usize) -> u8 {
        img.pixels()[y * img.resolution()[0] + x].a()
    }

    #[test]
    fn embedded_pngs_decode_with_the_expected_sizes() {
        let mark = decode(MARK_PNG).expect("mark decodes");
        assert_eq!(mark.resolution(), [192, 192]);
    }

    #[test]
    fn mark_slits_are_real_transparent_cutouts() {
        let mark = decode(MARK_PNG).expect("mark decodes");
        // 192 px = 600 単位 × 0.32。六角形の外 (左上の隅) は透明。
        assert_eq!(alpha_at(&mark, 2, 2), 0);
        // 左の本体 (80, 140 単位あたり) は不透明、首都の橙も不透明。
        let px = |ux: f32, uy: f32| ((ux * 0.32) as usize, (uy * 0.32) as usize);
        let (bx, by) = px(150.0, 330.0);
        assert_eq!(alpha_at(&mark, bx, by), 255);
        let (cx, cy) = px(420.0, 300.0);
        assert_eq!(alpha_at(&mark, cx, cy), 255);
        // 第 1 のスリット (46,277)→(221,246) の中点は透明な抜き (背景色で塗った線ではない)。
        let (sx, sy) = px(133.99, 261.45);
        assert_eq!(alpha_at(&mark, sx, sy), 0, "スリットは α = 0 の抜きであること");
        // 第 3 のスリット (291,395)→(444,356) の中点も同様。
        let (tx, ty) = px(367.5, 375.6);
        assert_eq!(alpha_at(&mark, tx, ty), 0);
    }

    #[test]
    fn light_mark_has_a_white_star_on_the_orange_capital() {
        let mark = decode(MARK_PNG).expect("mark decodes");
        let (x, y) = ((389.9_f32 * 0.32) as usize, (267.8_f32 * 0.32) as usize);
        let c = mark.pixels()[y * 192 + x];
        assert_eq!((c.r(), c.g(), c.b(), c.a()), (255, 255, 255, 255), "中央の★は白");
        let (x, y) = ((470.0_f32 * 0.32) as usize, (250.0_f32 * 0.32) as usize);
        let c = mark.pixels()[y * 192 + x];
        assert_eq!((c.r(), c.g(), c.b()), (0xFF, 0x54, 0x26), "首都の領域はブランド朱色");
    }

    #[test]
    fn brand_svgs_are_clean_and_cut_slits_with_a_mask() {
        for (name, svg) in [
            ("mark_light", include_str!("../../assets/brand/gse_mark_light.svg")),
            ("mark_dark", include_str!("../../assets/brand/gse_mark_dark.svg")),
            ("mark_small", include_str!("../../assets/brand/gse_mark_small.svg")),
            ("lockup_light", include_str!("../../assets/brand/gse_lockup_light.svg")),
            ("lockup_dark", include_str!("../../assets/brand/gse_lockup_dark.svg")),
        ] {
            assert!(!svg.contains("c2pa") && !svg.contains("<metadata"), "{name}: 来歴メタデータが残っている");
            assert!(svg.contains("<mask"), "{name}: スリットはマスクで透過抜きにする");
            assert!(!svg.contains("<rect"), "{name}: 地色の矩形を持たない (透過)");
            assert!(svg.len() < 8 * 1024, "{name}: {} bytes", svg.len());
            // 私的なパスが紛れ込んでいない。
            assert!(!svg.contains("C:\\") && !svg.contains("/Users/"), "{name}");
        }
        let light = include_str!("../../assets/brand/gse_mark_light.svg");
        assert!(light.contains("#FFFFFF"), "Light 版の★は白");
        assert!(include_str!("../../assets/brand/gse_mark_small.svg").contains("stroke-width=\"28\""), "小サイズ版はスリット 2 倍");
        assert!(light.contains("stroke-width=\"14\""));
    }
}
