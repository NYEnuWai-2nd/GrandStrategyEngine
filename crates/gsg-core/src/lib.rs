//! GrandStrategyEngine コア。
//!
//! UI / GPU クレートに一切依存しない純粋 Rust のワールドモデル。
//! - [`types`]: ID 型・データ型・イベント・エラー型
//! - [`world`]: [`World`] 本体、ピック、GPU 転送用 LUT 生成
//! - [`loader`]: `assets/` ディレクトリからの厳格ローダーとホットリロード
//! - [`command`]: [`SimCommand`] と [`World::apply_command`]
//! - `clock`: 決定論的なゲーム内時計 (tick と固定 365 日暦のみ。進行は [`World::step`] / [`World::step_n`])
//! - `adjacency`: CSR 隣接グラフ・海峡・UV 重心
//! - `pathfind`: 世代カウンタ式 A* 経路探索
//! - `console_parser`: コンソール入力のパーサ (SimCommand と問い合わせ [`Query`] のみ)
//! - [`rng`]: 決定論 PRNG [`SimRng`] (xoshiro256** / SplitMix64)
//! - `units`: ユニットの移動・占領と戦争状態 ([`World::units`] / [`World::at_war`] / [`World::can_enter`])
//! - `combat`: 戦闘の開始・解決・退却・回復 ([`World::battles`])
//! - `economy`: 資源・収入・部隊編成・勝敗判定 ([`World::stockpile`] / [`World::match_outcome`])
//! - [`replay`]: リプレイログ [`ReplayLog`] と再生・記録、動的状態ハッシュ [`World::state_hash`] の表示形式
//! - [`save`]: セーブデータ [`WorldSave`] ([`World::to_save`] / [`World::apply_save`])
//! - [`script`][]: 変数スキーマと式 (M4b-1。`data/variables.json`、[`World::eval_expr`])
//! - [`ai`]: 決定論 NPC AI ([`ai::decide_daily`]。日次処理で [`World::ai_realms`] を評価する)
//! - [`ai_profile`]: 陣営ごとの AI の調整値 (M4b-1。`scenario.json` の `ai_profiles`)
//! - [`loc`]: 文言の表 `loc/ja.json` (M4d。表示専用でハッシュに入らない)
//! - [`catalog`][]: 部隊の種類・地形・資源の定義 (M4d。`unit_types.json` / `terrains.json` / `resources.json`)
//! - [`modifiers`][]: 修正値レイヤー・州タグ・内訳 (M5a。`data/modifiers.json`)
//! - [`stats`][]: 宣言する数値・式で決まる強さ・条件・ステートと県の修正値・変数の毎日の変化 (M7c-2)
//! - [`projects`][]: 日数のかかる仕事 (M7d-1。`data/projects.json`)
//! - [`buildings`][]: 建った後に県やステートに残る施設 (M7d-2。`data/buildings.json`)
//! - [`diagnostics`][]: スクリプトの構造化診断 (M5a。I/O は CLI・MCP 側)
//! - [`capitals`][]: 勝利点と臨時首都 (M5a Step 4)
//! - [`cession`][]: 県ごとの所有の上書き・割譲講和・停戦 (M5b Step 1)
//! - [`diplomacy`][]: 防衛同盟と包囲網 (M6。`rules.diplomacy`)

pub mod adjacency;
pub mod ai;
pub mod ai_profile;
pub mod buildings;
pub mod capitals;
pub mod catalog;
pub mod cession;
pub mod clock;
mod combat;
pub mod command;
pub mod console_parser;
mod data_hash;
pub mod diagnostics;
pub mod diplomacy;
mod economy;
pub mod fixed;
pub mod loc;
pub mod loader;
pub mod modifiers;
pub mod peace;
pub mod pathfind;
pub mod projects;
pub mod replay;
pub mod rng;
pub mod save;
pub mod scenario;
pub mod script;
pub mod scripted;
pub mod stats;
pub mod types;
mod units;
pub mod vfs;
pub mod world;

#[cfg(test)]
mod test_support;

pub use adjacency::{AdjacencyEdge, AdjacencyEntry, AdjacencyGraph, EdgeKind, DIST_SCALE};
pub use ai::{decide_daily, unit_needs_orders, AiOrder, AiTraceEntry};
pub use ai_profile::{AiAlliance, AiAllianceDef, AiPriorities, AiProfile, AiProfileDef};
pub use clock::{
    CalendarDate, CalendarDays, CalendarError, GameClock, TickUnit, DEFAULT_MONTH_DAYS,
    DEFAULT_START_DAY, DEFAULT_START_HOUR, DEFAULT_START_MONTH, DEFAULT_START_YEAR,
    MAX_ADVANCE_TICKS, MAX_MONTHS,
};
pub use cession::{Cession, PeaceTerms};
pub use diplomacy::{
    alliance_acceptance, alliance_acceptance_with, AllianceFactors, AllianceProposal,
    AllianceReason, AllianceVerdict, CoalitionLeaveReason, DiplomacySnapshot, WarCallKind,
    WarCallerPreview,
};
pub use peace::{peace_acceptance, PeaceFactors, PeaceProposal, PeaceReason, PeaceVerdict};
pub use catalog::{Catalog, ResourceId, TerrainId, UnitType, UnitTypeId};
pub use combat::{attack_outlook, attack_outlook_with, required_attack_strength, required_attack_strength_with, AttackOutlook};
pub use command::{CommandResult, SimCommand};
pub use console_parser::{
    autocomplete_candidates, help_text, parse_console_line, ConsoleAction, Query,
};
pub use fixed::{Fixed, FixedError};
pub use loader::{
    load_from_dir, load_from_dir_with_warnings, load_scenario_display, SCENARIO_FILE,
};
pub use data_hash::STATE_HASH_VERSION;
pub use diagnostics::{DiagnosticKind, ScriptDiagnostic};
pub use modifiers::{
    compose as compose_modifier, ActiveModifier, Modifier, ModifierBreakdown, ModifierContribution,
    ModifierKind, ModifierSource, ModifierTarget, Modifiers, MODIFIERS_FILE,
};
pub use pathfind::{PathResult, Pathfinder};
pub use buildings::{Building, BuildingSlots, Buildings, PlaceBuilding, SlotGroup, BUILDINGS_FILE};
pub use projects::{
    ActiveProject, Project, ProjectCancelReason, ProjectGroup, ProjectTarget, ProjectTargetType, Projects,
    PROJECTS_FILE,
};
pub use replay::{
    format_hash, parse_hash, ReplayEntry, ReplayError, ReplayLog, ReplayOutcome, ReplayRecorder,
    REPLAY_FORMAT_VERSION,
};
pub use rng::SimRng;
pub use save::{
    SaveError, SavedAiOrder, SavedAlliance, SavedAllianceCooldown, SavedAllianceProposal, SavedBattle,
    SavedCoalition, SavedMovement, SavedProvince, SavedRealm, SavedState,
    SavedModifier, SavedOwnerOverride, SavedTemporaryCapital, SavedTruce, SavedUnit, SavedValue, SavedVariable, WorldSave,
    OLDEST_SUPPORTED_SAVE_FORMAT_VERSION,
    SAVE_FORMAT_VERSION,
};
pub use scenario::{
    DiplomacyRules, Labels, Rules, Scenario, ScenarioCategory, ScenarioDisplay, DEFAULT_AI_ATTACK_RATIO, DEFAULT_AI_WAR_STRENGTH_RATIO,
    DEFAULT_COMBAT_DAMAGE_RATE, DEFAULT_COMBAT_SPREAD_PERMILLE,
    DEFAULT_DEFENDER_BONUS, DEFAULT_RECOVERY_PER_DAY, DEFAULT_RESOURCE_LABEL,
    DEFAULT_RETREAT_THRESHOLD, DEFAULT_UNIT_MAX_STRENGTH, DEFAULT_UNIT_SPEED, MAX_TRUCE_DAYS,
};
pub use scripted::{
    AiChoiceCandidate, AiChoiceTrace, Decision, EventsFile, OnAction, OnActionsDef, PendingEvent,
    Scripted, ScriptedEvent, EVENTS_FILE,
};
pub use stats::{Stat, StatDisplay, StatGood, StatId, StatSide, StatUnit};
pub use types::{
    format_rgb_hex, Battle, BattleId, BattleSide, CommandError, LoadError, MapMode, MatchEndReason, ModifierPlace,
    MatchOutcome, MoveBlockReason, MoveCancelReason, Movement,
    ParseError, Province, ProvinceId, ProvinceKind, Realm, RealmId, State, StateId, Unit, UnitId,
    WorldEvent,
};
pub use world::{
    InitialUnit, LookupTables, World, HIERARCHY_FLAG_OCCUPIED, HIERARCHY_FLAG_SEA, LUT_ENTRIES, LUT_HEIGHT,
    LUT_WIDTH, PROVINCE_FLAG_IMPASSABLE, PROVINCE_FLAG_LAKE, PROVINCE_FLAG_SEA,
};
