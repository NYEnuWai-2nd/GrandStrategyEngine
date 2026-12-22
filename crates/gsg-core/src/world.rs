//! [`World`] 本体、ピック、GPU 転送用 LUT 生成。
//!
//! ID `0` の予約ルール:
//! - `ProvinceId(0)` = 海域/未定義 (`name: "海"`, `rgb: sea_rgb`, `state_id: StateId(0)`, `controller: RealmId(0)`)
//! - `StateId(0)` = 海域ダミーステート (`owner: RealmId(0)`、`provinces` は空)
//! - `RealmId(0)` = 無所属 (`tag: "NONE"`, `name: "無所属"`)

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::adjacency::AdjacencyGraph;
use crate::ai::AiOrder;
use crate::clock::{GameClock, MAX_ADVANCE_TICKS};
use crate::fixed::Fixed;
use crate::rng::SimRng;
use crate::scenario::Scenario;
use crate::script::{ScopeKey, Script, Value};
use crate::types::{
    Battle, CommandError, MapMode, MatchOutcome, Province, ProvinceId, ProvinceKind, Realm,
    RealmId, State, StateId, Unit, UnitId, WorldEvent,
};

/// `units.json` の 1 エントリ (検証・タグ解決済み)。ロード順に `UnitId(1)` から採番される。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct InitialUnit {
    pub owner: RealmId,
    pub province: ProvinceId,
    /// 初期兵力 (`None` = 省略 = `rules.unit_max_strength`)。
    pub strength: Option<Fixed>,
    /// M4d: 部隊の種類 (`units.json` の `type`。省略時は先頭の種類)。
    pub unit_type: crate::catalog::UnitTypeId,
}

/// LUT テクスチャの幅(固定)。座標は `(id % 256, id / 256)`。
pub const LUT_WIDTH: usize = 256;
/// LUT テクスチャの高さ(固定)。
pub const LUT_HEIGHT: usize = 256;
/// LUT のエントリ数 (`256 * 256`)。
pub const LUT_ENTRIES: usize = LUT_WIDTH * LUT_HEIGHT;

/// hierarchy LUT の `flags` ビット: 占領中 (`owner != controller` かつ海域でない)。
pub const HIERARCHY_FLAG_OCCUPIED: u16 = 1 << 0;
/// hierarchy LUT の `flags` ビット: 海域 (`ProvinceId(0)` または `Sea` / `Lake`)。
pub const HIERARCHY_FLAG_SEA: u16 = 1 << 1;

/// `flags_lut` (`R8Uint` 256x256) のビット: 海描画対象 (`ProvinceId(0)` / `Sea` / `Lake`)。
pub const PROVINCE_FLAG_SEA: u8 = 1 << 0;
/// `flags_lut` (`R8Uint` 256x256) のビット: 湖沼 (`Lake`)。`PROVINCE_FLAG_SEA` と併用する。
pub const PROVINCE_FLAG_LAKE: u8 = 1 << 1;
/// `flags_lut` (`R8Uint` 256x256) のビット: 通行不可 (`Impassable`)。
pub const PROVINCE_FLAG_IMPASSABLE: u8 = 1 << 2;

/// 無所属国 (`RealmId(0)`) の表示色。
pub(crate) const NONE_REALM_COLOR: [u8; 3] = [128, 128, 128];

#[derive(Clone, Debug)]
pub struct World {
    /// `index == ProvinceId.0`
    pub provinces: Vec<Province>,
    /// `index == StateId.0`
    pub states: Vec<State>,
    /// `index == RealmId.0`
    pub realms: Vec<Realm>,
    pub sea_rgb: [u8; 3],
    /// 大文字正規化済みタグ → 国 ID (`"NONE"` → `RealmId(0)` を含む)。
    pub tag_to_realm: HashMap<String, RealmId>,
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
    /// `id_grid` を GPU の ID テクスチャへ再転送する必要がある。
    pub id_texture_dirty: bool,
    /// LUT を再生成・再転送する必要がある。
    pub lookup_dirty: bool,
    /// ゲーム内時計 (`tick` と暦のみ。`reload` では tick だけ引き継がれる)。
    pub clock: GameClock,
    /// 暦・開始日時・UI ラベル (`data/scenario.json`。無ければ既定値)。
    pub scenario: Scenario,
    /// 陸路 + `adjacencies.json` の CSR 隣接グラフ (ロード時に構築)。
    pub adjacency: AdjacencyGraph,
    /// 決定論 PRNG。ロード時に `scenario.seed` で初期化し、`reload` では tick と同様に引き継ぐ。
    /// 読み取りは [`World::rng`]、書き込みはシミュレーション処理から `rng_mut()` (crate 内) のみ。
    rng: SimRng,
    /// ユニット (常に `UnitId` 昇順)。変更は `SimCommand` と tick 処理からのみ。
    pub(crate) units: Vec<Unit>,
    /// 次に採番する `UnitId` の値 (単調増加、再利用しない)。
    pub(crate) next_unit_id: u32,
    /// 戦争中の最上位 Realm のペア (`(小さい ID, 大きい ID)` に正規化)。
    pub(crate) wars: BTreeSet<(RealmId, RealmId)>,
    /// 進行中の戦闘 (常に `BattleId` 昇順。1 プロヴィンスにつき最大 1 つ)。
    pub(crate) battles: Vec<Battle>,
    /// 次に採番する `BattleId` の値 (単調増加、再利用しない)。
    pub(crate) next_battle_id: u32,
    /// `units.json` の初期配置 (静的データ。`None` = ファイルなし)。`data_hash` の対象。
    pub initial_units: Option<Vec<InitialUnit>>,
    /// M4a: `realms.json` の `stockpile` (静的データ。`index == RealmId.0`、`None` = 省略)。
    /// 1 つでも指定があれば `data_hash` の対象。
    pub(crate) initial_stockpiles: Vec<Option<Fixed>>,
    /// M4a: 各 Realm の資源 (動的状態。`index == RealmId.0`。足りない添字は 0 とみなす)。
    /// `Realm` は静的データなのでここに分けて持つ。`state_hash` と `WorldSave` の対象。
    pub(crate) stockpiles: Vec<Fixed>,
    /// M4a: 決着 (動的状態。一度決まったら上書きしない)。`state_hash` と `WorldSave` の対象。
    pub(crate) match_outcome: Option<MatchOutcome>,
    /// M4a Step 4: `realms.json` の `"ai": true` (静的データ。`index == RealmId.0`)。
    /// 1 つでも `true` があれば `data_hash` の対象。
    pub(crate) initial_ai: Vec<bool>,
    /// M4b-1: `realms.json` の `ai_profile` (静的データ。`index == RealmId.0`)。
    /// 1 つでも指定があれば `data_hash` の対象。
    pub(crate) realm_ai_profiles: Vec<Option<String>>,
    /// M4b-1: AI の判断の記録 (`None` = 記録しない)。デバッグ用で、`state_hash` にも
    /// `WorldSave` にも含めない (記録の有無でシミュレーションは変わらない)。
    pub(crate) ai_trace: Option<Vec<crate::ai::AiTraceEntry>>,
    /// M4a Step 4: AI が担当する Realm (動的状態。`SetRealmAi` で変わる)。`state_hash` と `WorldSave` の対象。
    pub(crate) ai_realms: BTreeSet<RealmId>,
    /// M4a Step 4: AI がユニットに出した移動命令の目標の記憶 (動的状態。目標が無効になったかの判定用)。
    /// `state_hash` と `WorldSave` の対象。
    pub(crate) ai_orders: BTreeMap<UnitId, AiOrder>,
    /// M4a Step 7: `RealmEliminated` を出し済みの最上位陣営 (動的状態。イベントを 1 回だけにする印)。
    /// `state_hash` と `WorldSave` の対象。
    pub(crate) eliminated_realms: BTreeSet<RealmId>,
    /// M4b-1: 変数スキーマ・Token・式で定義する値 (`data/variables.json`。静的データ)。
    /// ファイルがあるときだけ `data_hash` の対象。
    pub(crate) script: Arc<Script>,
    /// M4b-1: カスタム変数の値 (動的状態。既定値と同じ値は持たない)。`state_hash` と `WorldSave` の対象。
    pub(crate) variables: BTreeMap<(u32, ScopeKey), Value>,
    /// M4d: 部隊の種類・地形・資源 (静的データ。[`crate::catalog`])。宣言されたファイルの分だけ `data_hash` の対象。
    pub catalog: crate::catalog::Catalog,
    /// M4d: 各プロヴィンスの地形 (`provinces.json` の `terrain`。`index == ProvinceId.0`)。
    pub(crate) province_terrain: Vec<Option<crate::catalog::TerrainId>>,
    /// M4d: 各プロヴィンスの資源の産出 (`provinces.json` の `production`。`index == ProvinceId.0`)。
    pub(crate) province_production: Vec<Vec<(crate::catalog::ResourceId, Fixed)>>,
    /// M4d: `realms.json` の `stockpile` のうち既定の資源以外 (`[realm][資源の添字 - 1]`、`None` = 省略)。
    pub(crate) initial_extra_stockpiles: Vec<Vec<Option<Fixed>>>,
    /// M4d: 既定の資源以外の資源の量 (動的状態。`[realm][資源の添字 - 1]`)。資源が 2 種類以上のときだけ
    /// `state_hash` と `WorldSave` に書く。
    pub(crate) extra_stockpiles: Vec<Vec<Fixed>>,
    /// M4d: `province_production` に 1 つでも産出があるか (ロード時に決まるキャッシュ)。
    pub(crate) has_production: bool,
    /// ロード直後 (アセットそのもの) の `data_hash`。`None` = ローダーを通していない World。
    /// `data_hash` は所有・占領・宗主も対象にするのでプレイ中に変わる。セーブの照合にはこちらを使う。
    pub(crate) asset_data_hash: Option<u64>,
    /// M4b-2: イベント・ディシジョン (`data/events.json`。静的データ)。ファイルがあるときだけ `data_hash` の対象。
    pub(crate) scripted: Arc<crate::scripted::Scripted>,
    /// M4b-2: 決定を最後に実行した日 (動的状態。`(陣営, 決定の添字)`)。
    pub(crate) decision_uses: BTreeMap<(RealmId, u16), u64>,
    /// M4b-2: イベントが最後に起きた日 (動的状態。`(陣営, イベントの添字)`)。
    pub(crate) event_fires: BTreeMap<(RealmId, u16), u64>,
    /// M4b-2: 保留中のイベント (動的状態。ID 昇順)。
    pub(crate) pending_events: Vec<crate::scripted::PendingEvent>,
    /// M4b-2: 次に採番する保留の ID。
    pub(crate) next_pending_event: u32,
    /// M5a: 州タグの名前 (静的データ。UTF-8 バイト順、全州のタグの和集合)。
    pub(crate) tag_names: Vec<String>,
    /// M5a: 各州のタグ (`provinces.json` の `tags`。`index == ProvinceId.0`、`tag_names` の添字の昇順)。
    /// 1 つでもあれば `data_hash` の対象。
    pub(crate) province_tags: Vec<Vec<u16>>,
    /// M5a: 修正値の定義 (`data/modifiers.json`。静的データ)。ファイルがあるときだけ `data_hash` の対象。
    pub(crate) modifiers: Arc<crate::modifiers::Modifiers>,
    /// M5a: 動的に付いている修正値 (動的状態。`(陣営, 修正値の番号)` 昇順)。
    /// `modifiers.json` があるときだけ `state_hash` に書き、`WorldSave` (v6) の対象。
    pub(crate) active_modifiers: BTreeMap<(RealmId, u16), crate::modifiers::ActiveModifier>,
    /// M7c-2: ステートと県に付いている修正値 (動的状態。`(修正値の番号, 実体)` 昇順)。
    pub(crate) place_modifiers: BTreeMap<(u16, ScopeKey), crate::modifiers::ActiveModifier>,
    /// M7c-2: 日次に評価して保持する値 (動的状態。[`crate::stats`])。`place_modifiers` と合わせて、使う
    /// シナリオだけ `state_hash` に書き、`WorldSave` (v11) の対象。
    pub(crate) held: crate::stats::HeldValues,
    /// M7d-1: プロジェクトの定義 (`data/projects.json`。静的データ)。ファイルがあるときだけ `data_hash` の対象。
    pub(crate) projects: Arc<crate::projects::Projects>,
    /// M7d-1: 進行中のプロジェクト (動的状態。`(陣営, プロジェクトの番号, 対象)` 昇順)。`projects.json` があるときだけ
    /// `state_hash` に書き、`WorldSave` (v12) の対象。
    pub(crate) active_projects: BTreeMap<crate::projects::ProjectKey, crate::projects::ProjectProgress>,
    /// M7d-1: プロジェクトを完了した回数 (動的状態。`(陣営, プロジェクトの番号)` 昇順。0 回は持たない)。
    pub(crate) project_done: BTreeMap<(RealmId, u16), u32>,
    /// M7d-2: 施設の定義 (`data/buildings.json`。静的データ)。ファイルがあるときだけ `data_hash` の対象。
    pub(crate) buildings: Arc<crate::buildings::Buildings>,
    /// M7d-2: 施設のレベル (動的状態。`(施設の番号, 実体)` 昇順。0 は持たない)。`buildings.json` があるときだけ
    /// `state_hash` に書き、`WorldSave` (v13) の対象。
    pub(crate) building_levels: BTreeMap<(u16, ScopeKey), u32>,
    /// M5a Step 4: 州の勝利点 (`provinces.json` の `victory_points`。`index == ProvinceId.0`、既定 0)。
    /// 1 つでも 0 でなければ `data_hash` の対象。
    pub(crate) province_vp: Vec<u32>,
    /// M5a Step 4: `rules.capital_tag` の `tag_names` の添字 (静的データ。`None` = 首都の仕組みを使わない)。
    pub(crate) capital_tag: Option<u16>,
    /// M5a Step 4: 各陣営の本来の首都 (静的データ。`index == RealmId.0`。ロード時の所有で決まり、変わらない)。
    pub(crate) original_capitals: Vec<Option<ProvinceId>>,
    /// M5a Step 4: 臨時首都 (動的状態。陣営 → 州、ID 昇順)。`capital_tag` があるときだけ `state_hash` に書き、
    /// `WorldSave` (v7) の対象。
    pub(crate) temporary_capitals: BTreeMap<RealmId, ProvinceId>,
    /// M5a Step 4: AI の宣戦の閾値の揺らぎ `u ∈ [-1, 1]` (動的状態。`index == RealmId.0`、空 = まだ引いていない)。
    /// `ai_profiles` に `war_margin_jitter` があるときだけ、最初の AI の判断の前に乱数で引く。空でなければ
    /// `state_hash` に書き、`WorldSave` (v7) の対象。
    pub(crate) ai_war_jitter: Vec<Fixed>,
    /// M5b: 県ごとの所有の上書き (動的状態。州 → 所有者、ID 昇順。無い州はステートの所有者)。
    /// 正規化済み (ステートの所有者と同じ値は持たない。ステートの陸地がすべて同じ陣営の上書きなら
    /// ステートの所有者を移して消す。[`crate::cession`])。1 件以上あるときだけ `state_hash`・`data_hash` に書き、
    /// `WorldSave` (v8) の対象。
    pub(crate) owner_overrides: BTreeMap<ProvinceId, RealmId>,
    /// M5b: 停戦 (動的状態。講和した最上位陣営の組 `(小さい ID, 大きい ID)` → 明ける日 (`day_index`))。
    /// 1 件以上あるときだけ `state_hash` に書き、`WorldSave` (v8) の対象。
    pub(crate) truces: BTreeMap<(RealmId, RealmId), u64>,
    /// M5b Step 2: 戦争の開始日と戦線が最後に動いた日 (動的状態。`(小さい ID, 大きい ID)` → 日 (`day_index`))。
    /// `ai_profiles` に `peace` があるシナリオだけ記録する ([`crate::peace`])。1 件以上あるときだけ
    /// `state_hash` に書き、`WorldSave` (v9) の対象。
    pub(crate) war_started: BTreeMap<(RealmId, RealmId), crate::peace::WarDates>,
    /// M5b Step 2: プレイヤー (AI 担当でない陣営) への講和の提案 (動的状態。`(提案した陣営, 相手)` → 内容。
    /// 最上位陣営の組ごとに 1 件まで)。1 件以上あるときだけ `state_hash` に書き、`WorldSave` (v9) の対象。
    pub(crate) peace_proposals: BTreeMap<(RealmId, RealmId), crate::peace::PendingPeace>,
    /// M5b Step 2: `ai_profiles.<name>.peace.weariness` の式 (静的データ。プロファイル名 → 型付け済みの式)。
    /// 定義は `ai_profiles` 側で `data_hash` に入る。
    pub(crate) peace_weariness: Arc<BTreeMap<String, crate::script::Expr>>,
    /// M6: 防衛同盟 (動的状態。最上位陣営の組 `(小さい ID, 大きい ID)`。戦争中の組とは重ならない)。
    /// 1 件以上あるときだけ `state_hash` に書き、`WorldSave` (v10) の対象 ([`crate::diplomacy`])。
    pub(crate) alliances: BTreeSet<(RealmId, RealmId)>,
    /// M6: プレイヤーへの同盟の提案 (動的状態。`(提案した陣営, 相手)` → 内容。組ごとに 1 件まで)。
    pub(crate) alliance_proposals: BTreeMap<(RealmId, RealmId), crate::diplomacy::AllianceProposal>,
    /// M6: 同盟の提案の待ち期間 (動的状態。`(小さい ID, 大きい ID)` → この日から提案できる)。
    pub(crate) alliance_cooldowns: BTreeMap<(RealmId, RealmId), u64>,
    /// M6: 包囲網 (動的状態。標的 → 加盟国 (空にはならない)。1 陣営が加われる包囲網は 1 つまで)。
    pub(crate) coalitions: BTreeMap<RealmId, BTreeSet<RealmId>>,
    /// M5a: スクリプトの診断 (デバッグ用。`state_hash` にもセーブにも入れない)。
    pub(crate) diagnostics: crate::diagnostics::Diagnostics,
}

impl World {
    /// ID 0 の予約エントリのみを持つ空のワールド。
    pub fn empty(sea_rgb: [u8; 3]) -> Self {
        let mut tag_to_realm = HashMap::new();
        tag_to_realm.insert("NONE".to_string(), RealmId(0));
        let mut rgb_to_province = HashMap::new();
        rgb_to_province.insert(sea_rgb, ProvinceId(0));
        World {
            provinces: vec![Province {
                id: ProvinceId(0),
                name: "海".to_string(),
                rgb: sea_rgb,
                kind: ProvinceKind::Sea,
                state_id: None,
                controller: None,
            }],
            states: vec![State {
                id: StateId(0),
                name: "海".to_string(),
                owner: RealmId(0),
                color: sea_rgb,
                provinces: Vec::new(),
            }],
            realms: vec![Realm {
                id: RealmId(0),
                tag: "NONE".to_string(),
                name: "無所属".to_string(),
                color: NONE_REALM_COLOR,
                parent: None,
            }],
            sea_rgb,
            tag_to_realm,
            rgb_to_province,
            map_width: 0,
            map_height: 0,
            wrap_x: false,
            wrap_y: false,
            id_grid: Vec::new(),
            id_texture_dirty: true,
            lookup_dirty: true,
            clock: GameClock::default(),
            scenario: Scenario::default(),
            adjacency: AdjacencyGraph::empty(),
            rng: SimRng::from_seed(0),
            units: Vec::new(),
            next_unit_id: 1,
            wars: BTreeSet::new(),
            battles: Vec::new(),
            next_battle_id: 1,
            initial_units: None,
            initial_stockpiles: vec![None],
            stockpiles: vec![Fixed::ZERO],
            match_outcome: None,
            initial_ai: vec![false],
            realm_ai_profiles: vec![None],
            ai_trace: None,
            ai_realms: BTreeSet::new(),
            ai_orders: BTreeMap::new(),
            eliminated_realms: BTreeSet::new(),
            script: Arc::new(Script::default()),
            variables: BTreeMap::new(),
            scripted: Arc::new(crate::scripted::Scripted::default()),
            decision_uses: BTreeMap::new(),
            event_fires: BTreeMap::new(),
            pending_events: Vec::new(),
            next_pending_event: 0,
            tag_names: Vec::new(),
            province_tags: vec![Vec::new()],
            modifiers: Arc::new(crate::modifiers::Modifiers::default()),
            active_modifiers: BTreeMap::new(),
            place_modifiers: BTreeMap::new(),
            held: crate::stats::HeldValues::default(),
            projects: Arc::new(crate::projects::Projects::default()),
            active_projects: BTreeMap::new(),
            project_done: BTreeMap::new(),
            buildings: Arc::new(crate::buildings::Buildings::default()),
            building_levels: BTreeMap::new(),
            province_vp: vec![0],
            capital_tag: None,
            original_capitals: vec![None],
            temporary_capitals: BTreeMap::new(),
            ai_war_jitter: Vec::new(),
            owner_overrides: BTreeMap::new(),
            truces: BTreeMap::new(),
            war_started: BTreeMap::new(),
            peace_proposals: BTreeMap::new(),
            peace_weariness: Arc::new(BTreeMap::new()),
            alliances: BTreeSet::new(),
            alliance_proposals: BTreeMap::new(),
            alliance_cooldowns: BTreeMap::new(),
            coalitions: BTreeMap::new(),
            diagnostics: crate::diagnostics::Diagnostics::default(),
            catalog: crate::catalog::Catalog::default(),
            province_terrain: vec![None],
            province_production: vec![Vec::new()],
            initial_extra_stockpiles: vec![Vec::new()],
            extra_stockpiles: vec![Vec::new()],
            has_production: false,
            asset_data_hash: None,
        }
    }

    // ---- ユニット・戦争 (読み取り) ----

    /// 全ユニット (`UnitId` 昇順)。
    pub fn units(&self) -> &[Unit] {
        &self.units
    }

    /// ID でユニットを引く (二分探索)。
    pub fn unit(&self, id: UnitId) -> Option<&Unit> {
        self.unit_index(id).map(|i| &self.units[i])
    }

    pub(crate) fn unit_index(&self, id: UnitId) -> Option<usize> {
        self.units.binary_search_by_key(&id, |u| u.id).ok()
    }

    /// 指定プロヴィンスにいるユニット (`UnitId` 昇順)。
    pub fn units_at(&self, province: ProvinceId) -> impl Iterator<Item = &Unit> + '_ {
        self.units.iter().filter(move |u| u.location == province)
    }

    /// 次に採番される `UnitId` の値。
    pub fn next_unit_id(&self) -> u32 {
        self.next_unit_id
    }

    /// 進行中の戦闘 (`BattleId` 昇順)。
    pub fn battles(&self) -> &[Battle] {
        &self.battles
    }

    /// プロヴィンスで進行中の戦闘。
    pub fn battle_at(&self, province: ProvinceId) -> Option<&Battle> {
        self.battles.iter().find(|b| b.province == province)
    }

    /// 次に採番される `BattleId` の値。
    pub fn next_battle_id(&self) -> u32 {
        self.next_battle_id
    }

    /// 戦争中の最上位 Realm ペア (昇順、各ペアは `(小さい ID, 大きい ID)`)。
    pub fn wars(&self) -> &BTreeSet<(RealmId, RealmId)> {
        &self.wars
    }

    /// 2 つの Realm を `top_realm` に射影した正規化ペア。
    pub(crate) fn war_key(&self, a: RealmId, b: RealmId) -> (RealmId, RealmId) {
        let (ta, tb) = (self.top_realm(a), self.top_realm(b));
        if ta <= tb { (ta, tb) } else { (tb, ta) }
    }

    /// `a` と `b` の陣営 (最上位 Realm) が戦争中か。
    pub fn at_war(&self, a: RealmId, b: RealmId) -> bool {
        let key = self.war_key(a, b);
        key.0 != key.1 && self.wars.contains(&key)
    }

    /// ユニット所有者 `owner` がプロヴィンス `p` に進入できるか。
    ///
    /// `p` が `Land` (`Impassable` は不可) で、`controller` が `owner` の友軍 ([`World::is_friendly`]:
    /// 同じ陣営・M6 の同盟国・同じ標的と戦っている包囲網の仲間) か、`owner` と戦争中であること。
    /// 中立国 (無所属 `RealmId(0)` を含む) の領土には入れない。
    /// 経路の始点 (現在地) はこの判定に関係なく可とする (呼び出し側で扱う)。
    pub fn can_enter(&self, owner: RealmId, p: ProvinceId) -> bool {
        let Some(prov) = self.province(p) else {
            return false;
        };
        if p.0 == 0 || !prov.kind.is_land_passable() {
            return false;
        }
        match prov.controller {
            Some(c) => self.is_friendly(c, owner) || self.at_war(c, owner),
            None => false,
        }
    }

    /// `p` に `owner` と戦争中の陣営のユニットがいるか。
    pub fn has_hostile_unit(&self, owner: RealmId, p: ProvinceId) -> bool {
        self.units_at(p).any(|u| self.at_war(u.owner, owner))
    }

    /// 決定論 PRNG (読み取り専用。状態の確認・ハッシュ用)。
    pub fn rng(&self) -> &SimRng {
        &self.rng
    }

    /// 決定論 PRNG (書き込み)。シミュレーション処理 (と reload の状態引き継ぎ) からのみ使う。
    pub(crate) fn rng_mut(&mut self) -> &mut SimRng {
        &mut self.rng
    }

    /// PRNG を `SimRng::from_seed(seed)` で初期化し直す (CLI の `--seed`・リプレイ再生用)。
    /// tick やその他の状態は変えない。
    pub fn reseed(&mut self, seed: u64) {
        self.rng = SimRng::from_seed(seed);
    }

    /// 動的状態ハッシュ (FNV-1a 64bit)。毎 tick 変わりうる状態だけを対象にする。
    ///
    /// 対象 ([`STATE_HASH_VERSION`](crate::STATE_HASH_VERSION) = 6): `clock.tick` / `rng.state()` /
    /// `states[].owner` / `provinces[].controller` (`None` を区別) / `realms[].parent` /
    /// `units` (ID 昇順に id・owner・location・movement の有無・path・progress) /
    /// `next_unit_id` / `wars` (昇順) / 各ユニットの `strength` / `battles` / `next_battle_id` /
    /// 各 Realm の資源 (`stockpile`) / 決着 (`match_outcome`) / AI 担当 (`ai_realms`) と AI の目標 (`ai_orders`) /
    /// 脱落の印 (`eliminated_realms`。v6)。M5a 以降の「あるときだけ足す節」(修正値・臨時首都・
    /// M5b の県ごとの所有の上書き・停戦など) は [`STATE_HASH_VERSION`](crate::STATE_HASH_VERSION) の説明を参照。
    /// 静的データ (名前・色・暦・隣接・`id_grid`) は [`World::data_hash`] 側、
    /// dirty フラグ・LUT・経路探索キャッシュなどの派生状態はどちらにも含まない。
    /// 呼ばれたときだけ計算する (毎 tick 自動では計算しない)。
    pub fn state_hash(&self) -> u64 {
        crate::data_hash::compute_state(self)
    }

    /// ゲーム内時計 (読み取り専用)。
    pub fn clock(&self) -> &GameClock {
        &self.clock
    }

    /// シナリオ定義 (暦・開始日時・UI ラベル)。
    pub fn scenario(&self) -> &Scenario {
        &self.scenario
    }

    /// HUD・ログ表示用の現在日時。`scenario.json` に `month_names` があれば月名を使う。
    pub fn format_datetime(&self) -> String {
        let d = self.clock.current_date();
        let month = self.scenario.month_text(d.month);
        match self.clock.tick_unit {
            crate::clock::TickUnit::Hour => {
                format!("{:04}-{}-{:02} {:02}:00", d.year, month, d.day, d.hour)
            }
            crate::clock::TickUnit::Day => format!("{:04}-{}-{:02}", d.year, month, d.day),
        }
    }

    /// ロード済みコアデータの正規化ハッシュ (FNV-1a 64bit)。
    ///
    /// JSON の生バイトではなく構造体から計算するため、空白・改行コード・キー順では変わらない。
    /// `realms` / `states` / `provinces` / `scenario` / 隣接グラフ / `id_grid` が対象で、
    /// `lookup_dirty` / `id_texture_dirty` / `clock.tick` / PRNG 状態・`scenario.seed` は含まない。
    pub fn data_hash(&self) -> u64 {
        crate::data_hash::compute(self)
    }

    /// 読み込んだアセットの `data_hash` (ロード・リロード直後の値)。
    ///
    /// [`World::data_hash`] は `states[].owner` / `provinces[].controller` / `realms[].parent` も
    /// 対象にするため、コマンドや占領で値が変わる。こちらはロード時に控えた値で、プレイ中も変わらない
    /// (セーブデータ [`WorldSave`](crate::WorldSave) のアセット照合に使う)。
    /// ローダーを通していない World (`World::empty` から組み立てたもの) では現在の `data_hash`。
    pub fn asset_data_hash(&self) -> u64 {
        self.asset_data_hash.unwrap_or_else(|| self.data_hash())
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

    pub fn realm(&self, id: RealmId) -> Option<&Realm> {
        self.realms.get(id.0 as usize)
    }

    /// タグから国を引く(大文字小文字を区別しない)。
    pub fn realm_by_tag(&self, tag: &str) -> Option<RealmId> {
        self.tag_to_realm.get(&tag.trim().to_uppercase()).copied()
    }

    /// ステートの所有国。存在しないステートは `RealmId(0)`。
    pub fn state_owner(&self, state: StateId) -> RealmId {
        self.state(state).map_or(RealmId(0), |s| s.owner)
    }

    /// プロヴィンスの所有国。M5b: 県ごとの所有の上書き ([`World::owner_override`]) があればそれ、
    /// 無ければ親ステートの `owner`。ステートなし/存在しないプロヴィンスは `RealmId(0)`。
    pub fn province_owner(&self, prov: ProvinceId) -> RealmId {
        if let Some(&r) = self.owner_overrides.get(&prov) {
            return r;
        }
        self.province(prov)
            .and_then(|p| p.state_id)
            .map_or(RealmId(0), |sid| self.state_owner(sid))
    }

    fn realm_color(&self, id: RealmId) -> [u8; 3] {
        self.realm(id).map_or(NONE_REALM_COLOR, |c| c.color)
    }

    /// `parent` を辿った最上位の Realm。独立している (または存在しない) Realm はそのまま返す。
    ///
    /// ロード時と `SetParent` が循環を拒否するので必ず終端するが、直接書き換えられた
    /// 壊れたデータでも無限ループしないよう、Realm 数で探索を打ち切る。
    pub fn top_realm(&self, id: RealmId) -> RealmId {
        let mut cur = id;
        for _ in 0..self.realms.len() {
            match self.realm(cur).and_then(|r| r.parent) {
                Some(parent) => cur = parent,
                None => break,
            }
        }
        cur
    }

    /// 2 つの Realm の最上位が同じか (同じ陣営か)。
    ///
    /// **直接一致 `a == b` とは別物**: 宗主と傀儡 (`a != b`) でも、最上位が同じなら `true`。
    /// 直接の所有者・占領者を比べたいとき (例: `path ... same_owner`) は `==` を使うこと。
    pub fn same_top_realm(&self, a: RealmId, b: RealmId) -> bool {
        a == b || self.top_realm(a) == self.top_realm(b)
    }

    /// `index == RealmId.0` で最上位 Realm を引く表 (LUT 生成用に 1 回だけ計算する)。
    pub(crate) fn top_realm_table(&self) -> Vec<RealmId> {
        self.realms.iter().map(|r| self.top_realm(r.id)).collect()
    }

    /// 最上位 Realm の表から引く (表に無い ID は無所属)。
    pub(crate) fn top_of(tops: &[RealmId], id: RealmId) -> RealmId {
        tops.get(usize::from(id.0)).copied().unwrap_or(RealmId(0))
    }

    /// `mode` におけるプロヴィンスの基本色。国家モードは **最上位 Realm** (`top_realm(owner)`) の色。
    fn primary_rgb(&self, p: &Province, mode: MapMode, tops: &[RealmId]) -> [u8; 3] {
        if p.kind.is_water() {
            return self.sea_rgb;
        }
        match mode {
            MapMode::Country => {
                self.realm_color(Self::top_of(tops, self.province_owner(p.id)))
            }
            MapMode::State => p
                .state_id
                .and_then(|sid| self.state(sid))
                .map_or(NONE_REALM_COLOR, |s| s.color),
            MapMode::Province => p.rgb,
        }
    }

    /// 4 枚の LUT を `mode` で一括生成する (マップモードは `World` に持たず、呼び出し側が引数で渡す)。
    pub fn build_lookup(&self, mode: MapMode) -> LookupTables {
        let tops = self.top_realm_table();
        LookupTables {
            primary: self.primary_lut(mode, &tops),
            secondary: self.secondary_lut(&tops),
            hierarchy: self.hierarchy_lut(&tops),
            flags: self.build_flags_lut(),
        }
    }

    /// `Rgba8Unorm` 256x256 LUT。`rgb` = `mode` の色、`a` = Country モードで占領中なら 255、それ以外 0。
    ///
    /// 国家モードの色は `top_realm(owner)` の色 (傀儡国の領土は宗主国と同色)。
    /// 占領は `top_realm(controller) != top_realm(owner)` のときだけ (宗主国による傀儡国領の
    /// 駐留は占領斜線を出さない)。State / Province モードの色は Realm 階層の影響を受けない。
    pub fn build_primary_lut(&self, mode: MapMode) -> Vec<u8> {
        self.primary_lut(mode, &self.top_realm_table())
    }

    fn primary_lut(&self, mode: MapMode, tops: &[RealmId]) -> Vec<u8> {
        let mut lut = vec![0u8; LUT_ENTRIES * 4];
        for p in &self.provinces {
            let i = p.id.0 as usize * 4;
            let occupied = mode == MapMode::Country && self.is_occupied(p, tops);
            let [r, g, b] = self.primary_rgb(p, mode, tops);
            if let Some(slot) = lut.get_mut(i..i + 4) {
                slot.copy_from_slice(&[r, g, b, if occupied { 255 } else { 0 }]);
            }
        }
        lut
    }

    /// 占領中か: 陸地で `top_realm(controller) != top_realm(owner)`。
    fn is_occupied(&self, p: &Province, tops: &[RealmId]) -> bool {
        p.kind == ProvinceKind::Land
            && p.controller.is_some_and(|c| {
                Self::top_of(tops, self.province_owner(p.id)) != Self::top_of(tops, c)
            })
    }

    /// `Rgba8Unorm` 256x256 LUT。`rgb` = 占領者 (`top_realm(controller)`) の表示色、`a` = 255。
    pub fn build_secondary_lut(&self) -> Vec<u8> {
        self.secondary_lut(&self.top_realm_table())
    }

    fn secondary_lut(&self, tops: &[RealmId]) -> Vec<u8> {
        let mut lut = vec![0u8; LUT_ENTRIES * 4];
        for p in &self.provinces {
            let i = p.id.0 as usize * 4;
            let controller = p.controller.unwrap_or(RealmId(0));
            let [r, g, b] = self.realm_color(Self::top_of(tops, controller));
            if let Some(slot) = lut.get_mut(i..i + 4) {
                slot.copy_from_slice(&[r, g, b, 255]);
            }
        }
        lut
    }

    /// `Rgba16Uint` 256x256 LUT。`[state_id, top_realm(owner), top_realm(controller), flags]`。
    /// `flags` は [`HIERARCHY_FLAG_OCCUPIED`] / [`HIERARCHY_FLAG_SEA`] のビット和。
    ///
    /// 国境・前線のシェーダー判定が国家モードの色分け (最上位 Realm) と一致するよう、
    /// owner / controller 列は最上位 Realm の ID に射影している (傀儡国と宗主国の間に国境線は引かない)。
    pub fn build_hierarchy_lut(&self) -> Vec<u16> {
        self.hierarchy_lut(&self.top_realm_table())
    }

    fn hierarchy_lut(&self, tops: &[RealmId]) -> Vec<u16> {
        let mut lut = vec![0u16; LUT_ENTRIES * 4];
        for p in &self.provinces {
            let i = p.id.0 as usize * 4;
            let owner = Self::top_of(tops, self.province_owner(p.id));
            let controller = Self::top_of(tops, p.controller.unwrap_or(RealmId(0)));
            let mut flags = 0;
            if p.kind.is_water() {
                flags |= HIERARCHY_FLAG_SEA;
            } else if p.kind == ProvinceKind::Land && owner != controller {
                flags |= HIERARCHY_FLAG_OCCUPIED;
            }
            let state_id = p.state_id.map_or(0, |s| s.0);
            if let Some(slot) = lut.get_mut(i..i + 4) {
                slot.copy_from_slice(&[state_id, owner.0, controller.0, flags]);
            }
        }
        lut
    }

    /// `R8Uint` 256x256 LUT。各プロヴィンス種別のビットフラグ ([`PROVINCE_FLAG_SEA`] 等)。
    pub fn build_flags_lut(&self) -> Vec<u8> {
        let mut lut = vec![0u8; LUT_ENTRIES];
        for p in &self.provinces {
            let flags = match p.kind {
                ProvinceKind::Land => 0,
                ProvinceKind::Sea => PROVINCE_FLAG_SEA,
                ProvinceKind::Lake => PROVINCE_FLAG_SEA | PROVINCE_FLAG_LAKE,
                ProvinceKind::Impassable => PROVINCE_FLAG_IMPASSABLE,
            };
            if let Some(slot) = lut.get_mut(p.id.0 as usize) {
                *slot = flags;
            }
        }
        lut
    }

    // ---- 時間進行 ----

    /// 1 ティック進める。処理順は (1) 時計 (`DayChanged` / `MonthChanged`) → (2) 戦闘の解決 →
    /// (3) ユニットの移動・占領 → (M5a) (2)(3) のイベントへの `on_actions` → (4) 日次処理 (日付が変わった
    /// tick のみ): 修正値の期限切れ → 収入 → 補充 (兵力の回復。イベントなし) → 勝敗判定 (`MatchEnded`) →
    /// (M7d-1) プロジェクトの進み → NPC AI (未決着のとき。AI が適用したコマンドのイベントもこの戻り値に含む。[`crate::ai`] を参照) →
    /// `on_monthly` → イベント・ディシジョン → (M7d-1) AI が始めるプロジェクト → (M5a) 日次処理のイベントへの `on_actions`。
    /// 最後に `TickAdvanced` を返す。占領が変わったときだけ `lookup_dirty` を立てる。
    pub fn step(&mut self) -> Vec<WorldEvent> {
        self.advance_ticks(1)
    }

    /// `n` ティック進める。`n > MAX_ADVANCE_TICKS` はエラーで、`self` は変更しない。
    /// `n == 0` は何もせず空のイベント列を返す。
    ///
    /// 一括進行のイベント列は `n` 回の [`World::step`] を連結したものと
    /// (`TickAdvanced` を除いて) 一致する。
    pub fn step_n(&mut self, n: u32) -> Result<Vec<WorldEvent>, CommandError> {
        if n > MAX_ADVANCE_TICKS {
            return Err(CommandError::TickCountTooLarge {
                requested: n,
                max: MAX_ADVANCE_TICKS,
            });
        }
        Ok(self.advance_ticks(n))
    }

    fn advance_ticks(&mut self, n: u32) -> Vec<WorldEvent> {
        if n == 0 {
            return Vec::new();
        }
        let mut events = Vec::new();
        let mut remaining = u64::from(n);
        while remaining > 0 {
            // 移動中のユニットも戦闘も無ければ、次の日付境界までをまとめて進める (その間は tick 処理が
            // 何もしないので、イベント列・状態は 1 tick ずつと同じ)。日次処理 (収入・資源を払う補充・
            // 上限・勝敗判定・`max_days`・NPC AI) は日ごとに結果が変わりうるので、一括でも必ず日付境界で
            // 区切って 1 日ずつ行う (AI が出した移動命令は次の tick から per-tick 処理に戻る)。
            let idle =
                self.battles.is_empty() && self.units.iter().all(|u| u.movement.is_none());
            let chunk = if idle {
                remaining.min(self.clock.ticks_to_next_day())
            } else {
                1
            };
            let mark = events.len();
            let days = self.advance_clock(chunk, &mut events);
            if !idle {
                self.resolve_battles(&mut events);
                self.process_units(&mut events);
            }
            // M5a: tick 処理と日次処理のそれぞれの後で、出たイベントに `on_actions` を走らせる。
            self.dispatch_on_actions(&mut events, mark);
            for _ in 0..days {
                let mark = events.len();
                self.run_daily(&mut events);
                self.dispatch_on_actions(&mut events, mark);
            }
            remaining -= chunk;
        }
        events.push(WorldEvent::TickAdvanced {
            tick: self.clock.tick,
        });
        events
    }

    /// 時計を `n` tick 進め、跨いだ日・月の境界イベントを積む。戻り値は跨いだ日数。
    fn advance_clock(&mut self, n: u64, events: &mut Vec<WorldEvent>) -> u64 {
        let old_days = self.clock.day_index();
        self.clock.tick = self.clock.tick.saturating_add(n);
        let new_days = self.clock.day_index();
        for d in (old_days + 1)..=new_days {
            let (year, month, day) = self.clock.ymd_at_day(d);
            events.push(WorldEvent::DayChanged { year, month, day });
            if day == 1 {
                events.push(WorldEvent::MonthChanged { year, month });
            }
        }
        new_days.saturating_sub(old_days)
    }
}

/// [`World::build_lookup`] の結果 (GPU 転送用の LUT 一式)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookupTables {
    /// `Rgba8Unorm` 256x256: `rgb` = マップモードの色、`a` = 占領中。
    pub primary: Vec<u8>,
    /// `Rgba8Unorm` 256x256: `rgb` = 占領国の色。
    pub secondary: Vec<u8>,
    /// `Rgba16Uint` 256x256: `[state, owner, controller, flags]`。
    pub hierarchy: Vec<u16>,
    /// `R8Uint` 256x256: `ProvinceKind` フラグ (`PROVINCE_FLAG_*`)。
    pub flags: Vec<u8>,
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
        assert_eq!(w.realm_by_tag("aaa"), Some(RealmId(1)));
        assert_eq!(w.realm_by_tag(" Bbb "), Some(RealmId(2)));
        assert_eq!(w.realm_by_tag("none"), Some(RealmId(0)));
        assert_eq!(w.realm_by_tag("zzz"), None);
        assert_eq!(w.province_owner(ProvinceId(3)), RealmId(2));
        assert_eq!(w.province_owner(ProvinceId(0)), RealmId(0));
        assert_eq!(w.state_owner(StateId(1)), RealmId(1));
        assert!(w.province(ProvinceId(99)).is_none());
    }

    #[test]
    fn primary_lut_modes() {
        let mut w = sample_world();
        let lut = w.build_primary_lut(MapMode::Country);
        assert_eq!(lut.len(), LUT_ENTRIES * 4);
        assert_eq!(px(&lut, 0), &[0, 0, 255, 0]); // sea_rgb
        assert_eq!(px(&lut, 1), &[200, 0, 0, 0]); // AAA 色
        assert_eq!(px(&lut, 3), &[0, 200, 0, 0]); // BBB 色

        w.provinces[1].controller = Some(RealmId(2));
        let lut = w.build_primary_lut(MapMode::Country);
        assert_eq!(px(&lut, 1)[3], 255); // 占領中
        assert_eq!(px(&lut, 2)[3], 0);

        let lut = w.build_primary_lut(MapMode::State);
        assert_eq!(px(&lut, 1), &[10, 10, 10, 0]);
        let lut = w.build_primary_lut(MapMode::Province);
        assert_eq!(px(&lut, 1), &[1, 1, 1, 0]);
        assert_eq!(px(&lut, 0), &[0, 0, 255, 0]);
    }

    #[test]
    fn build_lookup_takes_mode_as_argument_and_does_not_mutate_world() {
        let mut w = sample_world();
        w.provinces[1].controller = Some(RealmId(2));
        let before = format!("{w:?}");
        for mode in [MapMode::Country, MapMode::State, MapMode::Province] {
            let t = w.build_lookup(mode);
            assert_eq!(t.primary, w.build_primary_lut(mode));
            assert_eq!(t.secondary, w.build_secondary_lut());
            assert_eq!(t.hierarchy, w.build_hierarchy_lut());
            assert_eq!(t.flags, w.build_flags_lut());
        }
        // マップモードを切り替えて LUT を作っても World は変化しない。
        assert_eq!(format!("{w:?}"), before);
        assert!(!before.contains("map_mode"));
        // `rules.unit_speed` と部隊の種類の `speed` はシミュレーションの値で、app の再生速度とは別物。
        assert!(!before.contains("paused"));
    }

    #[test]
    fn top_realm_follows_parents_through_three_levels() {
        use crate::test_support::realm_tree_world;
        let w = realm_tree_world();
        let id = |t: &str| w.realm_by_tag(t).unwrap();
        let (a, b, c, d) = (id("AAA"), id("BBB"), id("CCC"), id("DDD"));
        assert_eq!(w.realm(b).unwrap().parent, Some(a));
        assert_eq!(w.realm(c).unwrap().parent, Some(b));
        assert_eq!(w.realm(d).unwrap().parent, None);

        assert_eq!(w.top_realm(a), a);
        assert_eq!(w.top_realm(b), a);
        assert_eq!(w.top_realm(c), a, "CCC -> BBB -> AAA の 3 段");
        assert_eq!(w.top_realm(d), d);
        // 無所属 / 存在しない ID はそのまま。
        assert_eq!(w.top_realm(RealmId(0)), RealmId(0));
        assert_eq!(w.top_realm(RealmId(99)), RealmId(99));
    }

    #[test]
    fn same_top_realm_is_not_direct_equality() {
        use crate::test_support::realm_tree_world;
        let w = realm_tree_world();
        let id = |t: &str| w.realm_by_tag(t).unwrap();
        let (a, b, c, d) = (id("AAA"), id("BBB"), id("CCC"), id("DDD"));
        assert!(w.same_top_realm(a, a));
        assert!(w.same_top_realm(a, b), "宗主と傀儡は同じ陣営");
        assert!(w.same_top_realm(b, c), "同じ宗主を持つ傀儡同士");
        assert!(w.same_top_realm(a, c));
        assert!(!w.same_top_realm(c, d));
        assert!(!w.same_top_realm(a, d));
        assert!(w.same_top_realm(RealmId(0), RealmId(0)));
        assert!(!w.same_top_realm(RealmId(0), a));
        // 直接一致 (`==`) とは別物であること。
        assert_ne!(a, b);
    }

    #[test]
    fn top_realm_terminates_even_if_data_was_corrupted_into_a_cycle() {
        let mut w = crate::test_support::realm_tree_world();
        let (a, c) = (w.realm_by_tag("AAA").unwrap(), w.realm_by_tag("CCC").unwrap());
        w.realms[a.0 as usize].parent = Some(c); // ロード検証を迂回した不正データ
        let _ = w.top_realm(c); // 無限ループしない
        let _ = w.build_lookup(MapMode::Country);
    }

    #[test]
    fn puppet_territory_is_painted_in_suzerain_color_and_garrison_by_suzerain_is_not_occupation() {
        use crate::test_support::realm_tree_world;
        let mut w = realm_tree_world();
        let id = |w: &World, t: &str| w.realm_by_tag(t).unwrap();
        let (a, b, d) = (id(&w, "AAA"), id(&w, "BBB"), id(&w, "DDD"));
        let (aaa_rgb, ddd_rgb) = ([200, 0, 0], [200, 200, 0]);

        // P3 は傀儡 BBB の所有 (ステート 2) だが、国家モードでは宗主 AAA の色。
        assert_eq!(w.province_owner(ProvinceId(3)), b);
        assert_eq!(w.provinces[3].controller, Some(b));
        let lut = w.build_primary_lut(MapMode::Country);
        assert_eq!(px(&lut, 3), &[aaa_rgb[0], aaa_rgb[1], aaa_rgb[2], 0]);
        assert_eq!(px(&lut, 1), &[200, 0, 0, 0]);
        // State / Province モードは Realm 階層の影響を受けない。
        assert_eq!(px(&w.build_primary_lut(MapMode::State), 3), &[20, 20, 20, 0]);
        assert_eq!(px(&w.build_primary_lut(MapMode::Province), 3), &[3, 3, 3, 0]);

        // 宗主 AAA が傀儡 BBB の領土 P3 に駐留 → 占領斜線なし。
        w.provinces[3].controller = Some(a);
        let t = w.build_lookup(MapMode::Country);
        assert_eq!(px(&t.primary, 3), &[aaa_rgb[0], aaa_rgb[1], aaa_rgb[2], 0]);
        assert_eq!(&t.hierarchy[12..16], &[2, a.0, a.0, 0], "占領フラグなし");
        // 逆 (傀儡 BBB が宗主 AAA の領土 P1 に駐留) も同じ陣営なので占領ではない。
        w.provinces[1].controller = Some(b);
        let t = w.build_lookup(MapMode::Country);
        assert_eq!(px(&t.primary, 1)[3], 0);
        assert_eq!(t.hierarchy[4 + 3] & HIERARCHY_FLAG_OCCUPIED, 0);

        // 別陣営 DDD が P3 を占領 → 斜線あり。占領者色は DDD、owner 列は最上位 (AAA)。
        w.provinces[3].controller = Some(d);
        let t = w.build_lookup(MapMode::Country);
        assert_eq!(px(&t.primary, 3), &[aaa_rgb[0], aaa_rgb[1], aaa_rgb[2], 255]);
        assert_eq!(px(&t.secondary, 3), &[ddd_rgb[0], ddd_rgb[1], ddd_rgb[2], 255]);
        assert_eq!(&t.hierarchy[12..16], &[2, a.0, d.0, HIERARCHY_FLAG_OCCUPIED]);
        // State モードでは斜線 (alpha) は出ない。
        assert_eq!(px(&w.build_primary_lut(MapMode::State), 3)[3], 0);

        // 傀儡 CCC (BBB の傀儡 = AAA の孫) が占領した場合も、宗主 AAA の領土なら占領ではない。
        let c = id(&w, "CCC");
        w.provinces[3].controller = Some(c);
        let t = w.build_lookup(MapMode::Country);
        assert_eq!(px(&t.primary, 3)[3], 0);
    }

    #[test]
    fn secondary_and_hierarchy_lut() {
        let mut w = sample_world();
        w.provinces[1].controller = Some(RealmId(2));
        let sec = w.build_secondary_lut();
        assert_eq!(px(&sec, 1), &[0, 200, 0, 255]);
        assert_eq!(px(&sec, 2), &[200, 0, 0, 255]);

        let h = w.build_hierarchy_lut();
        assert_eq!(h.len(), LUT_ENTRIES * 4);
        assert_eq!(&h[4..8], &[1, 1, 2, HIERARCHY_FLAG_OCCUPIED]);
        assert_eq!(&h[8..12], &[1, 1, 1, 0]);
        assert_eq!(&h[0..4], &[0, 0, 0, HIERARCHY_FLAG_SEA]);
    }

    #[test]
    fn flags_lut_and_hierarchy_match_province_kinds() {
        let mut w = sample_world();
        // P4: Sea, P5: Lake, P6: Impassable (no state), P7: Impassable (in State 2)
        w.provinces.push(Province {
            id: ProvinceId(4),
            name: "Sea".into(),
            rgb: [4, 4, 4],
            kind: ProvinceKind::Sea,
            state_id: None,
            controller: None,
        });
        w.provinces.push(Province {
            id: ProvinceId(5),
            name: "Lake".into(),
            rgb: [5, 5, 5],
            kind: ProvinceKind::Lake,
            state_id: None,
            controller: None,
        });
        w.provinces.push(Province {
            id: ProvinceId(6),
            name: "Alps".into(),
            rgb: [6, 6, 6],
            kind: ProvinceKind::Impassable,
            state_id: None,
            controller: None,
        });
        w.provinces.push(Province {
            id: ProvinceId(7),
            name: "Sahara".into(),
            rgb: [7, 7, 7],
            kind: ProvinceKind::Impassable,
            state_id: Some(StateId(2)),
            controller: None,
        });

        let t = w.build_lookup(MapMode::Country);
        assert_eq!(t.flags.len(), LUT_ENTRIES);
        assert_eq!(t.flags[0], PROVINCE_FLAG_SEA);
        assert_eq!(t.flags[1], 0);
        assert_eq!(t.flags[4], PROVINCE_FLAG_SEA);
        assert_eq!(t.flags[5], PROVINCE_FLAG_SEA | PROVINCE_FLAG_LAKE);
        assert_eq!(t.flags[6], PROVINCE_FLAG_IMPASSABLE);
        assert_eq!(t.flags[7], PROVINCE_FLAG_IMPASSABLE);

        assert_eq!(&t.hierarchy[4 * 4..4 * 4 + 4], &[0, 0, 0, HIERARCHY_FLAG_SEA]);
        assert_eq!(&t.hierarchy[5 * 4..5 * 4 + 4], &[0, 0, 0, HIERARCHY_FLAG_SEA]);
        assert_eq!(&t.hierarchy[6 * 4..6 * 4 + 4], &[0, 0, 0, 0]);
        // Sahara has state 2 (owner BBB = 2), controller None (0), not occupied.
        assert_eq!(&t.hierarchy[7 * 4..7 * 4 + 4], &[2, 2, 0, 0]);

        // Sea / Lake get sea_rgb in primary LUT regardless of map mode; Impassable with state gets owner color.
        assert_eq!(px(&t.primary, 4), &[0, 0, 255, 0]);
        assert_eq!(px(&t.primary, 5), &[0, 0, 255, 0]);
        assert_eq!(px(&t.primary, 6), &[128, 128, 128, 0]);
        assert_eq!(px(&t.primary, 7), &[0, 200, 0, 0]);
        assert_eq!(px(&w.build_primary_lut(MapMode::Province), 4), &[0, 0, 255, 0]);
        assert_eq!(px(&w.build_primary_lut(MapMode::Province), 6), &[6, 6, 6, 0]);
    }
}
