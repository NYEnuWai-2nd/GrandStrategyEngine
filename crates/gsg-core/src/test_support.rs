//! テスト用フィクスチャ。

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::loader::load_from_dir;
use crate::world::World;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// テスト終了時 (panic 時を含む) に自動削除される一時ディレクトリ。
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(prefix: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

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
    /// 一意な一時ディレクトリに assets 構造を書き出して返す (Drop で自動削除)。
    pub fn write(&self) -> TempDir {
        let dir = TempDir::new("gsg_core_test");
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

/// 継続軌跡テスト: 「`setup` を適用して `t` tick 進めてセーブ → JSON を経由して別の `World` に
/// ロード → さらに `n` tick 進めた状態」と「止めずに `t + n` tick 進めた状態」が一致することを検査する。
///
/// - `world` は初期状態 (変更しない。各実行はそのクローンから始める)。
/// - `setup` は tick 0 で行う準備 (宣戦・移動命令など)。2 回呼ばれる。
/// - ロード直後の `state_hash`、その後の **毎 tick** の `state_hash` とイベント列を比較する
///   (食い違った最初の tick が分かる)。
/// - `n` は日付境界と戦闘解決をまたぐ長さにすること。日付境界 (`DayChanged`) はここで検査する。
///   戦闘などの検査は、戻り値 (継続区間 `n` tick のイベント列) で呼び出し側が行う。
///
/// 動的状態を `state_hash` には入れたが `WorldSave` に入れ忘れると、ロード直後の
/// `StateHashMismatch` で検出される。逆に、どちらにも入れ忘れた状態は継続区間の食い違いで検出される。
pub fn assert_save_load_trajectory_eq(
    world: &World,
    setup: impl Fn(&mut World),
    t: u64,
    n: u64,
) -> Vec<crate::types::WorldEvent> {
    use crate::save::WorldSave;
    use crate::types::WorldEvent;

    // 途中で止めてセーブする側。
    let mut paused = world.clone();
    setup(&mut paused);
    for _ in 0..t {
        paused.step();
    }
    let save = paused.to_save();
    let json = save.to_json_pretty();
    let parsed = WorldSave::from_json(&json).expect("セーブ JSON を読み戻せる");
    assert_eq!(parsed, save, "セーブ JSON の往復で内容が変わった");

    // 別の World (初期状態のクローンを 1 tick 進めて、ロード先の状態を変えておく) にロードする。
    let mut loaded = world.clone();
    loaded.step();
    loaded.lookup_dirty = false;
    loaded
        .apply_save(&parsed)
        .unwrap_or_else(|e| panic!("tick {t} のセーブをロードできない: {e}"));
    assert!(loaded.lookup_dirty, "ロード後は LUT の dirty が立つ");
    assert_eq!(
        loaded.state_hash(),
        paused.state_hash(),
        "ロード直後の state_hash が一致しない (tick {t})"
    );

    // 止めずに進める側。
    let mut straight = world.clone();
    setup(&mut straight);
    for _ in 0..t {
        straight.step();
    }
    assert_eq!(straight.state_hash(), loaded.state_hash(), "tick {t} の時点で一致しない");

    let mut events = Vec::new();
    for i in 1..=n {
        let expected = straight.step();
        let actual = loaded.step();
        assert_eq!(actual, expected, "ロード後 {i} tick 目 (tick {}) のイベントが一致しない", t + i);
        assert_eq!(
            loaded.state_hash(),
            straight.state_hash(),
            "ロード後 {i} tick 目 (tick {}) の state_hash が一致しない",
            t + i
        );
        events.extend(expected);
    }
    assert!(
        events.iter().any(|e| matches!(e, WorldEvent::DayChanged { .. })),
        "継続区間 n = {n} が日付境界をまたいでいない"
    );
    events
}
