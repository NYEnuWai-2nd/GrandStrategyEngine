//! GrandStrategyEngine コア。
//!
//! UI / GPU クレートに一切依存しない純粋 Rust のワールドモデル。
//! - [`types`]: ID 型・データ型・イベント・エラー型
//! - [`world`]: [`World`] 本体、ピック、GPU 転送用 LUT 生成
//! - [`loader`]: `assets/` ディレクトリからの厳格ローダーとホットリロード
//! - [`command`]: [`Command`] と [`World::apply_command`]
//! - `clock`: 決定論的なゲーム内時計 (固定 365 日暦)
//! - `adjacency`: CSR 隣接グラフ・海峡・UV 重心
//! - `pathfind`: 世代カウンタ式 A* 経路探索
//! - `console_parser`: コンソール入力のパーサ

pub mod adjacency;
pub mod clock;
pub mod command;
pub mod console_parser;
pub mod loader;
pub mod pathfind;
pub mod types;
pub mod world;

#[cfg(test)]
mod test_support;

pub use adjacency::{AdjacencyEdge, AdjacencyEntry, AdjacencyGraph, EdgeKind, DIST_SCALE};
pub use clock::{CalendarDate, GameClock, TickUnit, MAX_ADVANCE_TICKS};
pub use command::{Command, CommandResult};
pub use console_parser::{autocomplete_candidates, help_text, parse_console_line, ConsoleAction};
pub use loader::load_from_dir;
pub use pathfind::{PathResult, Pathfinder};
pub use types::{
    format_rgb_hex, CommandError, Country, CountryId, LoadError, MapMode, ParseError, Province,
    ProvinceId, State, StateId, WorldEvent,
};
pub use world::{
    World, HIERARCHY_FLAG_OCCUPIED, HIERARCHY_FLAG_SEA, LUT_ENTRIES, LUT_HEIGHT, LUT_WIDTH,
};
