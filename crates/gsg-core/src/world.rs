//! [`World`] 本体、ピック、GPU 転送用 LUT 生成。
//!
//! ID `0` の予約ルール:
//! - `ProvinceId(0)` = 海域/未定義 (`name: "海"`, `rgb: sea_rgb`, `state_id: StateId(0)`, `controller: CountryId(0)`)
//! - `StateId(0)` = 海域ダミーステート (`owner: CountryId(0)`、`provinces` は空)
//! - `CountryId(0)` = 無所属 (`tag: "NONE"`, `name: "無所属"`)

use std::collections::HashMap;

use crate::adjacency::AdjacencyGraph;
use crate::clock::GameClock;
use crate::types::{Country, CountryId, MapMode, Province, ProvinceId, State, StateId};

/// LUT テクスチャの幅(固定)。座標は `(id % 256, id / 256)`。
pub const LUT_WIDTH: usize = 256;
/// LUT テクスチャの高さ(固定)。
pub const LUT_HEIGHT: usize = 256;
/// LUT のエントリ数 (`256 * 256`)。
pub const LUT_ENTRIES: usize = LUT_WIDTH * LUT_HEIGHT;

/// hierarchy LUT の `flags` ビット: 占領中 (`owner != controller` かつ海域でない)。
pub const HIERARCHY_FLAG_OCCUPIED: u16 = 1 << 0;
/// hierarchy LUT の `flags` ビット: 海域 (`ProvinceId(0)`)。
pub const HIERARCHY_FLAG_SEA: u16 = 1 << 1;

/// 無所属国 (`CountryId(0)`) の表示色。
pub(crate) const NONE_COUNTRY_COLOR: [u8; 3] = [128, 128, 128];

#[derive(Clone, Debug)]
pub struct World {
    /// `index == ProvinceId.0`
    pub provinces: Vec<Province>,
    /// `index == StateId.0`
    pub states: Vec<State>,
    /// `index == CountryId.0`
    pub countries: Vec<Country>,
    pub sea_rgb: [u8; 3],
    /// 大文字正規化済みタグ → 国 ID (`"NONE"` → `CountryId(0)` を含む)。
    pub tag_to_country: HashMap<String, CountryId>,
    /// プロヴィンス RGB → ID (`sea_rgb` → `ProvinceId(0)` を含む)。
    pub rgb_to_province: HashMap<[u8; 3], ProvinceId>,
    pub map_width: u32,
    pub map_height: u32,
    /// 横方向 (X / 経度) にシームレスにループするか (例: メルカトル図法の世界地図)。
    pub wrap_x: bool,
    /// 縦方向 (Y / 緯度) にシームレスにループするか (例: トーラス型マップ)。
    pub wrap_y: bool,
    /// `len == map_width * map_height`。行優先で各ピクセルの `ProvinceId.0`。
    pub id_grid: Vec<u16>,
    pub map_mode: MapMode,
    /// `id_grid` を GPU の ID テクスチャへ再転送する必要がある。
    pub id_texture_dirty: bool,
    /// LUT を再生成・再転送する必要がある。
    pub lookup_dirty: bool,
    /// ゲーム内時計 (`reload` では引き継がれる)。
    pub clock: GameClock,
    /// 陸路 + `adjacencies.json` の CSR 隣接グラフ (ロード時に構築)。
    pub adjacency: AdjacencyGraph,
}

impl World {
    /// ID 0 の予約エントリのみを持つ空のワールド。
    pub fn empty(sea_rgb: [u8; 3]) -> Self {
        let mut tag_to_country = HashMap::new();
        tag_to_country.insert("NONE".to_string(), CountryId(0));
        let mut rgb_to_province = HashMap::new();
        rgb_to_province.insert(sea_rgb, ProvinceId(0));
        World {
            provinces: vec![Province {
                id: ProvinceId(0),
                name: "海".to_string(),
                rgb: sea_rgb,
                state_id: StateId(0),
                controller: CountryId(0),
            }],
            states: vec![State {
                id: StateId(0),
                name: "海".to_string(),
                owner: CountryId(0),
                color: sea_rgb,
                provinces: Vec::new(),
            }],
            countries: vec![Country {
                id: CountryId(0),
                tag: "NONE".to_string(),
                name: "無所属".to_string(),
                color: NONE_COUNTRY_COLOR,
            }],
            sea_rgb,
            tag_to_country,
            rgb_to_province,
            map_width: 0,
            map_height: 0,
            wrap_x: false,
            wrap_y: false,
            id_grid: Vec::new(),
            map_mode: MapMode::default(),
            id_texture_dirty: true,
            lookup_dirty: true,
            clock: GameClock::default(),
            adjacency: AdjacencyGraph::empty(),
        }
    }

    /// ゲーム内時計 (読み取り専用)。
    pub fn clock(&self) -> &GameClock {
        &self.clock
    }

    /// CSR 隣接グラフ (読み取り専用)。
    pub fn adjacency(&self) -> &AdjacencyGraph {
        &self.adjacency
    }

    /// 正規化 UV からプロヴィンスを O(1) で引く。
    /// `wrap_x` / `wrap_y` が有効な軸は `[0,1)` へ周期折り返しし、無効な軸の範囲外・NaN は `ProvinceId(0)`。
    pub fn pick_province_uv(&self, u: f32, v: f32) -> ProvinceId {
        let (w, h) = (self.map_width as usize, self.map_height as usize);
        if w == 0 || h == 0 || !u.is_finite() || !v.is_finite() {
            return ProvinceId(0);
        }
        let u = if self.wrap_x {
            let wrapped = u.rem_euclid(1.0);
            if wrapped >= 1.0 { 0.0 } else { wrapped }
        } else if (0.0..1.0).contains(&u) {
            u
        } else {
            return ProvinceId(0);
        };
        let v = if self.wrap_y {
            let wrapped = v.rem_euclid(1.0);
            if wrapped >= 1.0 { 0.0 } else { wrapped }
        } else if (0.0..1.0).contains(&v) {
            v
        } else {
            return ProvinceId(0);
        };
        // 丸め誤差で境界を超えないようにクランプする。
        let x = ((u * w as f32) as usize).min(w - 1);
        let y = ((v * h as f32) as usize).min(h - 1);
        self.id_grid
            .get(y * w + x)
            .map_or(ProvinceId(0), |&id| ProvinceId(id))
    }

    pub fn province(&self, id: ProvinceId) -> Option<&Province> {
        self.provinces.get(id.0 as usize)
    }

    pub fn state(&self, id: StateId) -> Option<&State> {
        self.states.get(id.0 as usize)
    }

    pub fn country(&self, id: CountryId) -> Option<&Country> {
        self.countries.get(id.0 as usize)
    }

    /// タグから国を引く(大文字小文字を区別しない)。
    pub fn country_by_tag(&self, tag: &str) -> Option<CountryId> {
        self.tag_to_country.get(&tag.trim().to_uppercase()).copied()
    }

    /// ステートの所有国。存在しないステートは `CountryId(0)`。
    pub fn state_owner(&self, state: StateId) -> CountryId {
        self.state(state).map_or(CountryId(0), |s| s.owner)
    }

    /// プロヴィンスの所有国(親ステートの `owner`)。存在しないプロヴィンスは `CountryId(0)`。
    pub fn province_owner(&self, prov: ProvinceId) -> CountryId {
        self.province(prov)
            .map_or(CountryId(0), |p| self.state_owner(p.state_id))
    }

    fn country_color(&self, id: CountryId) -> [u8; 3] {
        self.country(id).map_or(NONE_COUNTRY_COLOR, |c| c.color)
    }

    /// 現マップモードにおけるプロヴィンスの基本色。
    fn primary_rgb(&self, p: &Province) -> [u8; 3] {
        if p.id.0 == 0 {
            return self.sea_rgb;
        }
        match self.map_mode {
            MapMode::Country => self.country_color(self.province_owner(p.id)),
            MapMode::State => self.state(p.state_id).map_or(self.sea_rgb, |s| s.color),
            MapMode::Province => p.rgb,
        }
    }

    /// `Rgba8Unorm` 256x256 LUT。`rgb` = 現マップモードの色、
    /// `a` = Country モードで占領中(`owner != controller`)なら 255、それ以外 0。
    pub fn build_primary_lut(&self) -> Vec<u8> {
        let mut lut = vec![0u8; LUT_ENTRIES * 4];
        for p in &self.provinces {
            let i = p.id.0 as usize * 4;
            let occupied = self.map_mode == MapMode::Country
                && p.id.0 != 0
                && self.province_owner(p.id) != p.controller;
            let [r, g, b] = self.primary_rgb(p);
            if let Some(slot) = lut.get_mut(i..i + 4) {
                slot.copy_from_slice(&[r, g, b, if occupied { 255 } else { 0 }]);
            }
        }
        lut
    }

    /// `Rgba8Unorm` 256x256 LUT。`rgb` = 占領国(`controller`)の表示色、`a` = 255。
    pub fn build_secondary_lut(&self) -> Vec<u8> {
        let mut lut = vec![0u8; LUT_ENTRIES * 4];
        for p in &self.provinces {
            let i = p.id.0 as usize * 4;
            let [r, g, b] = self.country_color(p.controller);
            if let Some(slot) = lut.get_mut(i..i + 4) {
                slot.copy_from_slice(&[r, g, b, 255]);
            }
        }
        lut
    }

    /// `Rgba16Uint` 256x256 LUT。`[state_id, owner_country_id, controller_country_id, flags]`。
    /// `flags` は [`HIERARCHY_FLAG_OCCUPIED`] / [`HIERARCHY_FLAG_SEA`] のビット和。
    pub fn build_hierarchy_lut(&self) -> Vec<u16> {
        let mut lut = vec![0u16; LUT_ENTRIES * 4];
        for p in &self.provinces {
            let i = p.id.0 as usize * 4;
            let owner = self.province_owner(p.id);
            let mut flags = 0;
            if p.id.0 == 0 {
                flags |= HIERARCHY_FLAG_SEA;
            } else if owner != p.controller {
                flags |= HIERARCHY_FLAG_OCCUPIED;
            }
            if let Some(slot) = lut.get_mut(i..i + 4) {
                slot.copy_from_slice(&[p.state_id.0, owner.0, p.controller.0, flags]);
            }
        }
        lut
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_world;

    fn px(lut: &[u8], id: usize) -> &[u8] {
        &lut[id * 4..id * 4 + 4]
    }

    #[test]
    fn pick_inside_and_outside() {
        let w = sample_world();
        // 4x2: 行0 = [0,1,1,0], 行1 = [2,2,3,3]
        assert_eq!(w.pick_province_uv(0.30, 0.25), ProvinceId(1));
        assert_eq!(w.pick_province_uv(0.0, 0.75), ProvinceId(2));
        assert_eq!(w.pick_province_uv(0.99, 0.99), ProvinceId(3));
        assert_eq!(w.pick_province_uv(0.0, 0.0), ProvinceId(0));
        assert_eq!(w.pick_province_uv(-0.1, 0.5), ProvinceId(0));
        assert_eq!(w.pick_province_uv(1.0, 0.5), ProvinceId(0));
        assert_eq!(w.pick_province_uv(0.5, 1.5), ProvinceId(0));
        assert_eq!(w.pick_province_uv(f32::NAN, 0.5), ProvinceId(0));
    }

    #[test]
    fn pick_wrapped_axes() {
        let mut w = sample_world();
        // 4x2: 行0 = [0,1,1,0], 行1 = [2,2,3,3]
        w.wrap_x = true;
        assert_eq!(w.pick_province_uv(1.30, 0.25), ProvinceId(1));
        assert_eq!(w.pick_province_uv(-0.70, 0.25), ProvinceId(1));
        assert_eq!(w.pick_province_uv(-0.01, 0.75), ProvinceId(3));
        // wrap_y はまだ false なので縦範囲外は海
        assert_eq!(w.pick_province_uv(0.30, 1.25), ProvinceId(0));

        w.wrap_y = true;
        assert_eq!(w.pick_province_uv(0.30, 1.25), ProvinceId(1));
        assert_eq!(w.pick_province_uv(1.0, -0.25), ProvinceId(2));
        assert_eq!(w.pick_province_uv(f32::INFINITY, 0.5), ProvinceId(0));
    }

    #[test]
    fn lookups() {
        let w = sample_world();
        assert_eq!(w.country_by_tag("aaa"), Some(CountryId(1)));
        assert_eq!(w.country_by_tag(" Bbb "), Some(CountryId(2)));
        assert_eq!(w.country_by_tag("none"), Some(CountryId(0)));
        assert_eq!(w.country_by_tag("zzz"), None);
        assert_eq!(w.province_owner(ProvinceId(3)), CountryId(2));
        assert_eq!(w.province_owner(ProvinceId(0)), CountryId(0));
        assert_eq!(w.state_owner(StateId(1)), CountryId(1));
        assert!(w.province(ProvinceId(99)).is_none());
    }

    #[test]
    fn primary_lut_modes() {
        let mut w = sample_world();
        let lut = w.build_primary_lut();
        assert_eq!(lut.len(), LUT_ENTRIES * 4);
        assert_eq!(px(&lut, 0), &[0, 0, 255, 0]); // sea_rgb
        assert_eq!(px(&lut, 1), &[200, 0, 0, 0]); // AAA 色
        assert_eq!(px(&lut, 3), &[0, 200, 0, 0]); // BBB 色

        w.provinces[1].controller = CountryId(2);
        let lut = w.build_primary_lut();
        assert_eq!(px(&lut, 1)[3], 255); // 占領中
        assert_eq!(px(&lut, 2)[3], 0);

        w.map_mode = MapMode::State;
        let lut = w.build_primary_lut();
        assert_eq!(px(&lut, 1), &[10, 10, 10, 0]);
        w.map_mode = MapMode::Province;
        let lut = w.build_primary_lut();
        assert_eq!(px(&lut, 1), &[1, 1, 1, 0]);
        assert_eq!(px(&lut, 0), &[0, 0, 255, 0]);
    }

    #[test]
    fn secondary_and_hierarchy_lut() {
        let mut w = sample_world();
        w.provinces[1].controller = CountryId(2);
        let sec = w.build_secondary_lut();
        assert_eq!(px(&sec, 1), &[0, 200, 0, 255]);
        assert_eq!(px(&sec, 2), &[200, 0, 0, 255]);

        let h = w.build_hierarchy_lut();
        assert_eq!(h.len(), LUT_ENTRIES * 4);
        assert_eq!(&h[4..8], &[1, 1, 2, HIERARCHY_FLAG_OCCUPIED]);
        assert_eq!(&h[8..12], &[1, 1, 1, 0]);
        assert_eq!(&h[0..4], &[0, 0, 0, HIERARCHY_FLAG_SEA]);
    }
}
