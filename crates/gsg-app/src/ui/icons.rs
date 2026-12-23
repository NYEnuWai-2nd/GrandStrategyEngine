//! 組み込みピクトグラム (28 種の 64×64 `.a8` アルファマスク) の読み込みと描画。
//!
//! 外部画像デコーダを増やさず `include_bytes!` で 4,096 bytes の生アルファマスクを埋め込み、
//! 初回使用時に白 RGB + α テクスチャとして 1 回だけ `egui::Context` にアップロードする。
//! 描画時のティント色で黒 (`#111111`)・白 (`#FFFFFF`)・赤 (`#C42820`)・青 (`#1C569E`)・緑 (`#187A3E`) へ染められる。

use eframe::egui::{self, Color32, ColorImage, Painter, Pos2, Rect, TextureHandle, TextureOptions};

/// 64×64 ピクトグラムの 1 辺のピクセル数。
pub const ICON_DIM: usize = 64;
/// 1 ファイルあたりの生バイト数 (`64 × 64`)。
pub const ICON_BYTES: usize = ICON_DIM * ICON_DIM;

/// UI で使う 28 種類のピクトグラム。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Supply,
    Flag,
    Crown,
    Helmet,
    Swords,
    Shield,
    Globe,
    Ledger,
    MapPol,
    MapReg,
    MapTer,
    Compass,
    Policy,
    Cavalry,
    Artillery,
    Iron,
    /// 地図の首都マーカー (州タグ `capital`)。
    Star,
    /// 地図の大都市マーカー (州タグ `metropolis`)。
    City,
    /// 地図の臨時首都マーカー (中抜きの星)。州タグではなく動的な状態 (`World::temporary_capital_of`) から出る。
    StarHollow,
    /// 停戦 (砂時計。残り日数がある)。
    Hourglass,
    /// 包囲網 (1 国を四方から囲む)。
    Coalition,
    /// 講和 (平和の鳩)。
    Dove,
    /// 日数のかかる仕事 (ずらした 3 本の棒)。
    Progress,
    /// 停止中 (2 本の縦棒)。
    Pause,
    /// 施設: 工場 (のこぎり屋根と煙突)。
    Factory,
    /// 施設: 軍需 (2 発の砲弾)。
    Arms,
    /// 施設: 要塞 (銃眼のある城壁)。
    Fort,
    /// 施設: 港 (錨)。
    Port,
}

impl Icon {
    pub const ALL: [Self; 28] = [
        Self::Supply,
        Self::Flag,
        Self::Crown,
        Self::Helmet,
        Self::Swords,
        Self::Shield,
        Self::Globe,
        Self::Ledger,
        Self::MapPol,
        Self::MapReg,
        Self::MapTer,
        Self::Compass,
        Self::Policy,
        Self::Cavalry,
        Self::Artillery,
        Self::Iron,
        Self::Star,
        Self::City,
        Self::StarHollow,
        Self::Hourglass,
        Self::Coalition,
        Self::Dove,
        Self::Progress,
        Self::Pause,
        Self::Factory,
        Self::Arms,
        Self::Fort,
        Self::Port,
    ];

    const fn index(self) -> usize {
        match self {
            Self::Supply => 0,
            Self::Flag => 1,
            Self::Crown => 2,
            Self::Helmet => 3,
            Self::Swords => 4,
            Self::Shield => 5,
            Self::Globe => 6,
            Self::Ledger => 7,
            Self::MapPol => 8,
            Self::MapReg => 9,
            Self::MapTer => 10,
            Self::Compass => 11,
            Self::Policy => 12,
            Self::Cavalry => 13,
            Self::Artillery => 14,
            Self::Iron => 15,
            Self::Star => 16,
            Self::City => 17,
            Self::StarHollow => 18,
            Self::Hourglass => 19,
            Self::Coalition => 20,
            Self::Dove => 21,
            Self::Progress => 22,
            Self::Pause => 23,
            Self::Factory => 24,
            Self::Arms => 25,
            Self::Fort => 26,
            Self::Port => 27,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Supply => "supply",
            Self::Flag => "flag",
            Self::Crown => "crown",
            Self::Helmet => "helmet",
            Self::Swords => "swords",
            Self::Shield => "shield",
            Self::Globe => "globe",
            Self::Ledger => "ledger",
            Self::MapPol => "map_pol",
            Self::MapReg => "map_reg",
            Self::MapTer => "map_ter",
            Self::Compass => "compass",
            Self::Policy => "policy",
            Self::Cavalry => "cavalry",
            Self::Artillery => "artillery",
            Self::Iron => "iron",
            Self::Star => "star",
            Self::City => "city",
            Self::StarHollow => "star_hollow",
            Self::Hourglass => "hourglass",
            Self::Coalition => "coalition",
            Self::Dove => "dove",
            Self::Progress => "progress",
            Self::Pause => "pause",
            Self::Factory => "factory",
            Self::Arms => "arms",
            Self::Fort => "fort",
            Self::Port => "port",
        }
    }

    pub const fn alpha_mask(self) -> &'static [u8; ICON_BYTES] {
        match self {
            Self::Supply => include_bytes!("../../assets/icons/supply.a8"),
            Self::Flag => include_bytes!("../../assets/icons/flag.a8"),
            Self::Crown => include_bytes!("../../assets/icons/crown.a8"),
            Self::Helmet => include_bytes!("../../assets/icons/helmet.a8"),
            Self::Swords => include_bytes!("../../assets/icons/swords.a8"),
            Self::Shield => include_bytes!("../../assets/icons/shield.a8"),
            Self::Globe => include_bytes!("../../assets/icons/globe.a8"),
            Self::Ledger => include_bytes!("../../assets/icons/ledger.a8"),
            Self::MapPol => include_bytes!("../../assets/icons/map_pol.a8"),
            Self::MapReg => include_bytes!("../../assets/icons/map_reg.a8"),
            Self::MapTer => include_bytes!("../../assets/icons/map_ter.a8"),
            Self::Compass => include_bytes!("../../assets/icons/compass.a8"),
            Self::Policy => include_bytes!("../../assets/icons/policy.a8"),
            Self::Cavalry => include_bytes!("../../assets/icons/cavalry.a8"),
            Self::Artillery => include_bytes!("../../assets/icons/artillery.a8"),
            Self::Iron => include_bytes!("../../assets/icons/iron.a8"),
            Self::Star => include_bytes!("../../assets/icons/star.a8"),
            Self::City => include_bytes!("../../assets/icons/city.a8"),
            Self::StarHollow => include_bytes!("../../assets/icons/star_hollow.a8"),
            Self::Hourglass => include_bytes!("../../assets/icons/hourglass.a8"),
            Self::Coalition => include_bytes!("../../assets/icons/coalition.a8"),
            Self::Dove => include_bytes!("../../assets/icons/dove.a8"),
            Self::Progress => include_bytes!("../../assets/icons/progress.a8"),
            Self::Pause => include_bytes!("../../assets/icons/pause.a8"),
            Self::Factory => include_bytes!("../../assets/icons/factory.a8"),
            Self::Arms => include_bytes!("../../assets/icons/arms.a8"),
            Self::Fort => include_bytes!("../../assets/icons/fort.a8"),
            Self::Port => include_bytes!("../../assets/icons/port.a8"),
        }
    }
}

/// 28 種のピクトグラムの GPU テクスチャハンドル一式 (`Arc` 共有のため軽量 `Clone`)。
#[derive(Clone)]
pub struct PictogramAtlas {
    textures: [TextureHandle; 28],
}

impl PictogramAtlas {
    /// 全 28 枚の 64×64 `.a8` マスクを白 RGB + α テクスチャとしてアップロードする。
    pub fn load(ctx: &egui::Context) -> Self {
        let textures = Icon::ALL.map(|icon| {
            let pixels: Vec<Color32> = icon
                .alpha_mask()
                .iter()
                .map(|&a| Color32::from_rgba_unmultiplied(255, 255, 255, a))
                .collect();
            let image = ColorImage::new([ICON_DIM, ICON_DIM], pixels);
            ctx.load_texture(format!("gsg_icon_{}", icon.name()), image, TextureOptions::LINEAR)
        });
        Self { textures }
    }

    pub fn texture(&self, icon: Icon) -> &TextureHandle {
        &self.textures[icon.index()]
    }
}

const ATLAS_DATA_KEY: &str = "gsg_pictogram_atlas";

/// `egui::Context` にキャッシュされた [`PictogramAtlas`] を返す (初回のみロード)。
pub fn atlas(ctx: &egui::Context) -> PictogramAtlas {
    let id = egui::Id::unique(ATLAS_DATA_KEY);
    if let Some(cached) = ctx.data(|d| d.get_temp::<PictogramAtlas>(id)) {
        return cached;
    }
    // load_texture を ctx.data_mut クロージャの外で呼ぶことで再入ロックを避ける。
    let loaded = PictogramAtlas::load(ctx);
    ctx.data_mut(|d| d.insert_temp(id, loaded.clone()));
    loaded
}

const FULL_UV: Rect = Rect {
    min: Pos2::new(0.0, 0.0),
    max: Pos2::new(1.0, 1.0),
};

/// `rect` に指定色でティントしたピクトグラムを直接描く。
pub fn paint_icon(painter: &Painter, atlas: &PictogramAtlas, icon: Icon, rect: Rect, tint: Color32) {
    painter.image(atlas.texture(icon).id(), rect, FULL_UV, tint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_masks_are_64x64_with_both_transparent_and_opaque_pixels() {
        for icon in Icon::ALL {
            let mask = icon.alpha_mask();
            assert_eq!(mask.len(), ICON_BYTES, "{}", icon.name());
            assert!(mask.contains(&0), "{} has no transparent background", icon.name());
            assert!(
                mask.iter().any(|&a| a > 200),
                "{} has no opaque foreground",
                icon.name()
            );
        }
    }

    #[test]
    fn hollow_star_is_the_outline_of_the_star() {
        let (solid, hollow) = (Icon::Star.alpha_mask(), Icon::StarHollow.alpha_mask());
        let at = |m: &[u8; ICON_BYTES], x: usize, y: usize| m[y * ICON_DIM + x];
        // 星の中心 (32, 35) は ★ では塗られ、☆ では抜ける。縁の腕の途中 (上の頂点の近く) はどちらも塗られる。
        assert!(at(solid, 32, 35) > 200 && at(hollow, 32, 35) < 30);
        assert!(at(solid, 32, 12) > 200 && at(hollow, 32, 9) > 200);
        let fill = |m: &[u8; ICON_BYTES]| m.iter().filter(|&&a| a >= 128).count();
        assert!(fill(hollow) < fill(solid) && fill(hollow) * 10 > fill(solid) * 3, "線画としての塗り率");
    }

    #[test]
    fn atlas_is_cached_on_egui_context() {
        let ctx = egui::Context::default();
        let a1 = atlas(&ctx);
        let a2 = atlas(&ctx);
        for icon in Icon::ALL {
            assert_eq!(a1.texture(icon).id(), a2.texture(icon).id(), "{}", icon.name());
        }
    }
}
