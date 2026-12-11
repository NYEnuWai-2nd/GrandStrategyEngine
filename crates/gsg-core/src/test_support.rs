//! テスト用フィクスチャ。

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::loader::load_from_dir;
use crate::world::World;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// 4x2 マップ: 行0 = [海, P1, P1, 海], 行1 = [P2, P2, P3, P3]。
pub struct Fixture {
    /// `assets/` からの相対パス (既定 `data/realms.json`。旧名 `data/countries.json` の互換テスト用に変更できる)。
    pub realms_file: &'static str,
    pub realms: String,
    pub states: String,
    pub provinces: String,
    pub pixels: Vec<[u8; 3]>,
}

impl Default for Fixture {
    fn default() -> Self {
        let sea = [0, 0, 255];
        Fixture {
            realms_file: "data/realms.json",
            realms: r#"[
                {"tag":"AAA","name":"Alpha","color":[200,0,0]},
                {"tag":"BBB","name":"Beta","color":[0,200,0]},
                {"tag":"CCC","name":"Gamma","color":[0,0,200]}]"#
                .into(),
            states: r#"[
                {"id":1,"name":"S1","owner":"AAA","color":[10,10,10]},
                {"id":2,"name":"S2","owner":"BBB","color":[20,20,20]}]"#
                .into(),
            provinces: r#"{"sea_rgb":[0,0,255],"provinces":[
                {"id":1,"name":"P1","rgb":[1,1,1],"state_id":1},
                {"id":2,"name":"P2","rgb":[2,2,2],"state_id":1},
                {"id":3,"name":"P3","rgb":[3,3,3],"state_id":2}]}"#
                .into(),
            pixels: vec![
                sea,
                [1, 1, 1],
                [1, 1, 1],
                sea, //
                [2, 2, 2],
                [2, 2, 2],
                [3, 3, 3],
                [3, 3, 3],
            ],
        }
    }
}

impl Fixture {
    /// 一意な一時ディレクトリに assets 構造を書き出して返す。
    pub fn write(&self) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("gsg_core_test_{}_{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::create_dir_all(dir.join("map")).unwrap();
        std::fs::write(dir.join(self.realms_file), &self.realms).unwrap();
        std::fs::write(dir.join("data/states.json"), &self.states).unwrap();
        std::fs::write(dir.join("data/provinces.json"), &self.provinces).unwrap();
        let mut img = image::RgbImage::new(4, 2);
        for (i, px) in self.pixels.iter().enumerate() {
            img.put_pixel((i % 4) as u32, (i / 4) as u32, image::Rgb(*px));
        }
        img.save(dir.join("map/japan_provinces.png")).unwrap();
        dir
    }
}

pub fn sample_world() -> World {
    load_from_dir(Fixture::default().write()).unwrap()
}

/// 宗主ツリー付きの 4 Realm: `AAA (独立) <- BBB <- CCC` の 3 段と、独立の `DDD`。
/// ステート 1 (P1, P2) は AAA、ステート 2 (P3) は BBB の所有。
pub fn realm_tree_fixture() -> Fixture {
    Fixture {
        realms: r#"[
            {"tag":"AAA","name":"Alpha","color":[200,0,0]},
            {"tag":"BBB","name":"Beta","color":[0,200,0],"parent":"AAA"},
            {"tag":"CCC","name":"Gamma","color":[0,0,200],"parent":"bbb"},
            {"tag":"DDD","name":"Delta","color":[200,200,0],"parent":null}]"#
            .into(),
        ..Fixture::default()
    }
}

pub fn realm_tree_world() -> World {
    load_from_dir(realm_tree_fixture().write()).unwrap()
}
