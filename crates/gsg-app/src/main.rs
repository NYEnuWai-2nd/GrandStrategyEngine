//! GrandStrategyEngine アプリケーション。
//!
//! eframe (wgpu バックエンド) 上で、CentralPanel にカスタム WGSL パイプラインでマップを描き、
//! その上に egui の HUD / コンソールを重ねる。

mod app_command;
mod audio;
mod box_select;
mod camera;
mod capture;
mod prefs;
mod render;
mod saves;
mod session;
mod share;
mod ui;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(test)]
mod flow_tests;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// `std::time::Instant::now()` は wasm32-unknown-unknown で panic するので、Web では web-time の同名型を使う。
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use eframe::egui;
use gsg_core::{
    Fixed, MapMode, PathResult, Pathfinder, ProvinceId, ProvinceKind, RealmId, SimCommand, TickUnit, UnitId, World,
};

use app_command::{AppCommand, DEFAULT_SPEED, MAX_SPEED, MIN_SPEED};
use camera::Camera2D;
use render::GpuStats;
use saves::SaveEntry;
use session::{Confirm, EndScreen, Phase, ToastState};
use ui::console::{Console, LogKind, PathOverlayCmd, SubmitOutcome};
use ui::diplomacy_map::{MapView, Scene};
use ui::hud::{self, LeftFocus, Notice, OverlayView};
use ui::loc::{Lang, LangPref};
use ui::nation_view::{DipNav, DipPage};
use ui::projects::ProjectNav;
use ui::selection::{BoxGesture, GestureOutcome, UnitSelection};
use ui::theme;
use ui::units::UnitMarker;
use ui::{UiMode, UiScale};

// ---------------------------------------------------------------------------
// 時間駆動 (dt アキュムレータ)
// ---------------------------------------------------------------------------

/// フレーム経過時間のクランプ (ウィンドウ移動・スリープ復帰時のスパイク防止)。
const MAX_FRAME_DT_SECS: f64 = 0.25;
/// 1 フレームで進める最大ティック数。超過分は破棄して UI フリーズ / Spiral of Death を防ぐ。
const MAX_TICKS_PER_FRAME: u32 = 16;

/// 速度 (`1..=5`) ごとの目標ティックレート (ティック/秒)。範囲外の速度はクランプする。
fn ticks_per_sec(unit: TickUnit, speed: u8) -> f64 {
    let i = usize::from(speed.clamp(MIN_SPEED, MAX_SPEED) - MIN_SPEED);
    match unit {
        // 1 日 = 24 ティック: 6 秒/日, 2 秒/日, 1 秒/日, 3 日/秒, 10 日/秒
        TickUnit::Hour => [4.0, 12.0, 24.0, 72.0, 240.0][i],
        TickUnit::Day => [1.0, 3.0, 6.0, 15.0, 30.0][i],
    }
}

/// 実時間 → ゲームティック変換と再生状態 (`speed` / `paused`)。
///
/// `gsg-core` の `World` / `GameClock` は再生状態を持たない。`Instant` も持たないのでアプリ側で保持する。
#[derive(Clone, Debug)]
struct TickDriver {
    last: Option<Instant>,
    /// 未消化ティック (小数含む)。
    accumulator: f64,
    /// 再生速度 `MIN_SPEED..=MAX_SPEED`。
    speed: u8,
    /// 一時停止中か (起動直後は停止中)。
    paused: bool,
}

impl Default for TickDriver {
    fn default() -> Self {
        Self {
            last: None,
            accumulator: 0.0,
            speed: DEFAULT_SPEED,
            paused: true,
        }
    }
}

impl TickDriver {
    /// このフレームで進めるべきティック数を返す (現在の `speed` / `paused` と時間単位から算出)。
    fn step(&mut self, now: Instant, unit: TickUnit) -> u32 {
        self.accumulate(now, self.paused, ticks_per_sec(unit, self.speed))
    }

    /// `step` の本体 (`paused` / `rate` を明示)。
    ///
    /// - 一時停止中は状態をリセットして 0。
    /// - 再生開始直後のフレームは基準時刻の記録のみ (停止中の待ち時間を加算しない)。
    /// - `MAX_TICKS_PER_FRAME` を超える分は破棄する (端数も捨てる)。
    fn accumulate(&mut self, now: Instant, paused: bool, rate: f64) -> u32 {
        if paused {
            self.last = None;
            self.accumulator = 0.0;
            return 0;
        }
        let Some(prev) = self.last.replace(now) else {
            return 0;
        };
        let dt = now.saturating_duration_since(prev).as_secs_f64().min(MAX_FRAME_DT_SECS);
        self.accumulator += dt * rate.max(0.0);
        let raw = self.accumulator.floor();
        if raw < 1.0 {
            0
        } else if raw <= f64::from(MAX_TICKS_PER_FRAME) {
            self.accumulator -= raw;
            raw as u32
        } else {
            self.accumulator = 0.0;
            MAX_TICKS_PER_FRAME
        }
    }
}

// ---------------------------------------------------------------------------
// 経路オーバーレイ
// ---------------------------------------------------------------------------

/// 保持中の経路要求と最新の探索結果。領土変更時は同条件で自動再計算する。
#[derive(Clone, Debug, PartialEq, Eq)]
struct ActivePathOverlay {
    from: ProvinceId,
    to: ProvinceId,
    same_owner: bool,
    /// `None` = 現状では到達不可 (要求は保持し、領土変更で再び到達可能になれば復活する)。
    result: Option<PathResult>,
}

/// 経路探索を実行する (陸の経路: `Land` のみ進入可)。`same_owner` は始点の実効支配国 (`controller`) 一致のみ通行可。
fn compute_path(
    pathfinder: &mut Pathfinder,
    world: &World,
    from: ProvinceId,
    to: ProvinceId,
    same_owner: bool,
) -> (Option<PathResult>, Duration) {
    let started = Instant::now();
    let graph = world.adjacency();
    let result = if same_owner {
        let start_controller = world.province(from).and_then(|p| p.controller);
        pathfinder.find_path(graph, from, to, |p| {
            world.province(p).is_some_and(|q| {
                q.kind == gsg_core::ProvinceKind::Land
                    && start_controller.is_some()
                    && q.controller == start_controller
            })
        })
    } else {
        pathfinder.find_path(graph, from, to, |p| {
            world
                .province(p)
                .is_some_and(|q| q.kind == gsg_core::ProvinceKind::Land)
        })
    };
    (result, started.elapsed())
}

/// アセットディレクトリとして妥当か (必須データファイルの存在で判定)。
/// `realms.json` の旧名 `countries.json` (互換) も受け付ける。
fn looks_like_assets_dir(dir: &Path) -> bool {
    let data = dir.join("data");
    gsg_core::vfs::is_file(&data.join("realms.json")) || gsg_core::vfs::is_file(&data.join("countries.json"))
}

/// CLI 引数から `--assets <dir>` / `--assets=<dir>` を取り出す。
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn parse_assets_arg(args: &[String]) -> Option<PathBuf> {
    parse_flag_value(args, "--assets").map(PathBuf::from)
}

/// CLI 引数から `--select <province_id>` / `--select=<province_id>` を取り出す。
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn parse_select_arg(args: &[String]) -> Option<ProvinceId> {
    parse_flag_value(args, "--select")
        .and_then(|v| v.parse::<u16>().ok())
        .map(ProvinceId)
}

/// CLI 引数に `--dev` (開発者モードで起動) があるか。
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn parse_dev_arg(args: &[String]) -> bool {
    args.iter().any(|a| a == "--dev")
}

/// CLI 引数から `--lang <ja|en>` / `--lang=<ja|en>` を取り出す (日本語・英語以外の値は無視する)。
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn parse_lang_arg(args: &[String]) -> Option<Lang> {
    parse_flag_value(args, "--lang").and_then(Lang::from_code)
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn parse_flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let eq_prefix = format!("{flag}=");
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == flag {
            return it.next().map(String::as_str);
        }
        if let Some(v) = a.strip_prefix(&eq_prefix) {
            return Some(v);
        }
    }
    None
}

/// アセットディレクトリを探索する。
///
/// 優先順: CLI `--assets` → `<cwd>/assets/prototype` → `<cwd>/assets`
/// → `<cwd>/../../assets/prototype` → `<cwd>/../../assets` (crates/gsg-app から実行時)
/// → 実行ファイルの祖先ディレクトリの `assets/prototype` → `assets`。
fn find_assets_dir(cli: Option<&Path>, cwd: &Path, exe: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(dir) = cli {
        return if looks_like_assets_dir(dir) {
            Ok(dir.to_path_buf())
        } else {
            Err(format!(
                "--assets で指定されたディレクトリ `{}` に data/realms.json (または旧名 countries.json) がありません",
                dir.display()
            ))
        };
    }
    let mut candidates = Vec::new();
    let mut push_root = |root: PathBuf| {
        candidates.push(root.join("assets").join("prototype"));
        candidates.push(root.join("assets"));
    };
    push_root(cwd.to_path_buf());
    push_root(cwd.join("..").join(".."));
    if let Some(exe) = exe {
        for d in exe.ancestors().skip(1).take(5) {
            push_root(d.to_path_buf());
        }
    }
    candidates
        .iter()
        .find(|d| looks_like_assets_dir(d))
        .cloned()
        .ok_or_else(|| {
            let tried: Vec<String> = candidates.iter().map(|d| d.display().to_string()).collect();
            format!(
                "assets ディレクトリが見つかりません (--assets <dir> で指定可能)。探索先: {}",
                tried.join(", ")
            )
        })
}

/// 通知文の言語切り替え。プレイヤーモードは表示言語の文言の表を引き、開発者モードは日本語の既定文のまま
/// (コンソールは日本語固定)。
fn ln(mode: UiMode, key: &str, ja: &str, args: &[(&str, &str)]) -> String {
    match mode {
        UiMode::Developer => gsg_core::loc::format_loc(ja, args),
        UiMode::Player => ui::loc::tf(key, ja, args),
    }
}

/// 通知に出す仕事の名前 (`名前（対象）`)。定義から消えていれば id。
fn project_event_name(world: &World, id: &str, target: gsg_core::ProjectTarget, mode: UiMode) -> String {
    match world.projects().index(id) {
        Some(k) => ui::projects::full_name(world, k, target, mode),
        None => id.to_string(),
    }
}

/// ワールドイベントの通知文 (コンソール・HUD 共通)。
///
/// 文末は「〜しました」「〜されました」に揃える。開発者モードは内部 ID (`ユニット #1` / `大阪 (27)` /
/// `戦闘 #3`) を含め、プレイヤーモードは含めない (ユニットは単に「ユニット」と呼ぶ)。
fn event_note(world: &World, e: &gsg_core::WorldEvent, mode: UiMode) -> Option<String> {
    use gsg_core::{BattleSide, MoveBlockReason, WorldEvent};
    let place = |p: ProvinceId| ui::province_display(world, p, mode);
    let realm = |r: gsg_core::RealmId| ui::realm_display(world, r, mode);
    let unit = |id: UnitId| match mode {
        UiMode::Developer => format!("ユニット #{id}"),
        UiMode::Player => ui::loc::t("unit.generic", "ユニット"),
    };
    let battle = |id| ui::battles::battle_title(id, mode);
    Some(match *e {
        WorldEvent::UnitMoveBlocked { unit: u, at, next, reason } => {
            let why = match reason {
                MoveBlockReason::CannotEnter => ln(mode, "note.move.cannot_enter", "進入できません", &[]),
                MoveBlockReason::HostileUnit => ln(mode, "note.move.hostile", "敵ユニットがいます", &[]),
            };
            ln(mode, "note.move_blocked", "{unit}の移動が{at}で止まりました ({next}に{why})", &[("unit", &unit(u)), ("at", &place(at)), ("next", &place(next)), ("why", &why)])
        }
        WorldEvent::BattleStarted { battle: b, province } => {
            ln(mode, "note.battle_started", "{place}で{battle}が開始されました", &[("place", &place(province)), ("battle", &battle(b))])
        }
        WorldEvent::BattleEnded { battle: b, province, winner } => {
            let result = match winner {
                Some(BattleSide::Attacker) => ln(mode, "note.battle.attacker_won", "決着しました (攻撃側の勝利)", &[]),
                Some(BattleSide::Defender) => ln(mode, "note.battle.defender_won", "決着しました (防御側の勝利)", &[]),
                None => ln(mode, "note.battle.interrupted", "中断されました (講和など)", &[]),
            };
            ln(mode, "note.battle_ended", "{place}の{battle}が{result}", &[("place", &place(province)), ("battle", &battle(b)), ("result", &result)])
        }
        WorldEvent::UnitDestroyed { unit: u, battle: b } => {
            ln(mode, "note.unit_destroyed", "{unit}が{battle}で壊滅しました", &[("unit", &unit(u)), ("battle", &battle(b))])
        }
        WorldEvent::UnitExpelled { unit: u, from, to } => {
            ln(mode, "note.unit_expelled", "{unit}は{from}に入れなくなったため{to}へ移されました", &[("unit", &unit(u)), ("from", &place(from)), ("to", &place(to))])
        }
        WorldEvent::UnitRetreated { unit: u, from, to } if from == to => {
            ln(mode, "note.unit_retreat_stay", "{unit}が{from}から退却しました (その場に留まります)", &[("unit", &unit(u)), ("from", &place(from))])
        }
        WorldEvent::UnitRetreated { unit: u, from, to } => {
            ln(mode, "note.unit_retreated", "{unit}が{from}から{to}へ退却しました", &[("unit", &unit(u)), ("from", &place(from)), ("to", &place(to))])
        }
        WorldEvent::UnitRecruited { unit: u, owner, province, cost } => {
            let resource = &ui::loc::label_resource(world);
            match mode {
                UiMode::Developer => format!(
                    "{}が{}で部隊 (ユニット #{u}) を編成しました ({resource} {cost} を消費)",
                    realm(owner),
                    place(province)
                ),
                UiMode::Player => ln(mode, "note.recruited", "{realm}が{place}で部隊を編成しました ({resource} {cost} を消費)", &[("realm", &realm(owner)), ("place", &place(province)), ("resource", resource), ("cost", &cost.to_string())]),
            }
        }
        WorldEvent::MatchEnded { winner, reason } => ui::outcome::match_end_note(world, winner, reason, realm),
        WorldEvent::WarDeclared { a, b } => {
            ln(mode, "note.war_declared", "{a}と{b}が戦争状態に入りました", &[("a", &realm(a)), ("b", &realm(b))])
        }
        // AI の陣営は陸地をすべて失った日に降伏して滅ぶ (部隊が残っていても。コアの economy.rs の 3.)。
        WorldEvent::RealmEliminated { realm: r } if world.is_ai(r) => {
            ln(mode, "note.ai_surrendered", "{realm}は陸地をすべて失い、降伏しました", &[("realm", &realm(r))])
        }
        WorldEvent::RealmEliminated { realm: r } => {
            ln(mode, "note.eliminated", "{realm}はすべての領土と部隊を失い、脱落しました", &[("realm", &realm(r))])
        }
        WorldEvent::EventFired { realm: r, event: ref id, .. } => {
            let title = match mode {
                UiMode::Player => world.scripted().event_index(id).map_or_else(|| id.clone(), |i| ui::loc::event_title(&world.scripted().events[i])),
                UiMode::Developer => world.scripted().event_index(id).map_or_else(|| id.clone(), |i| world.scripted().events[i].title.clone()),
            };
            ln(mode, "note.event_fired", "{realm}に出来事「{title}」が起きました", &[("realm", &realm(r)), ("title", &title)])
        }
        WorldEvent::EventOptionChosen { realm: r, event: ref id, option, timeout, .. } => {
            let data = world.scripted();
            let ev = data.event_index(id).map(|i| &data.events[i]);
            let title = match (ev, mode) {
                (Some(e), UiMode::Player) => ui::loc::event_title(e),
                (Some(e), UiMode::Developer) => e.title.clone(),
                (None, _) => id.clone(),
            };
            let choice = match (ev, mode) {
                (Some(e), UiMode::Player) => ui::loc::event_option_name(e, usize::from(option)),
                (Some(e), UiMode::Developer) => e.options.get(usize::from(option)).map(|o| o.name.clone()),
                (None, _) => None,
            }
            .unwrap_or_else(|| "?".to_string());
            let how = if timeout { ln(mode, "note.event_timeout", "期限切れで", &[]) } else { String::new() };
            ln(mode, "note.event_chosen", "{realm}は出来事「{title}」で{how}「{choice}」を選びました", &[("realm", &realm(r)), ("title", &title), ("how", &how), ("choice", &choice)])
        }
        WorldEvent::DecisionTaken { realm: r, decision: ref id } => {
            let data = world.scripted();
            let name = match mode {
                UiMode::Player => data.decision_index(id).map_or_else(|| id.clone(), |i| ui::loc::decision_name(&data.decisions[i])),
                UiMode::Developer => data.decision_index(id).map_or_else(|| id.clone(), |i| data.decisions[i].name.clone()),
            };
            ln(mode, "note.decision_taken", "{realm}は政策「{name}」を実行しました", &[("realm", &realm(r)), ("name", &name)])
        }
        WorldEvent::ProjectStarted { realm: r, ref project, target } => {
            if !mode.is_developer() {
                return None;
            }
            format!("{}が{}を始めました", realm(r), project_event_name(world, project, target, mode))
        }
        WorldEvent::ProjectCompleted { realm: r, ref project, target } => {
            let name = project_event_name(world, project, target, mode);
            match mode {
                UiMode::Developer => format!("{}の{name}が完了しました", realm(r)),
                UiMode::Player => ln(mode, "projects.note.completed", "{name}が完了しました", &[("name", &name)]),
            }
        }
        WorldEvent::ProjectCancelled { realm: r, ref project, target, reason } => {
            let name = project_event_name(world, project, target, mode);
            match mode {
                UiMode::Developer => format!("{}の{name}が消えました ({})", realm(r), reason.code()),
                UiMode::Player if reason == gsg_core::ProjectCancelReason::TargetLost => {
                    ln(mode, "projects.note.target_lost", "対象を失い、{name}が中止になりました", &[("name", &name)])
                }
                UiMode::Player => return None,
            }
        }
        WorldEvent::ScriptEffectFailed { realm: r, ref source, ref reason } => match mode {
            UiMode::Developer => format!("{}の効果 ({source}) を飛ばしました: {reason}", realm(r)),
            UiMode::Player => return None,
        },
        WorldEvent::RealmAiChanged { realm: r, enabled } => {
            let state = if enabled {
                ln(mode, "note.ai_on", "AI が担当するようになりました", &[])
            } else {
                ln(mode, "note.ai_off", "AI の担当から外れました", &[])
            };
            ln(mode, "note.ai_changed", "{realm}は{state}", &[("realm", &realm(r)), ("state", &state)])
        }
        // M5a: 修正値の付与・解除 (首都陥落とその奪還など)。
        WorldEvent::ModifierAdded { realm: r, ref modifier, until_day } => {
            let days = until_day.map(|d| d.saturating_sub(world.clock().day_index()));
            modifier_note(world, if days.is_some() { "added" } else { "added_forever" }, &realm(r), modifier, days, mode)
        }
        WorldEvent::ModifierRemoved { realm: r, ref modifier, expired, .. } => {
            modifier_note(world, if expired { "expired" } else { "removed" }, &realm(r), modifier, None, mode)
        }
        // M7c-2: ステートと県の修正値 (開発者モードのログだけ)。
        WorldEvent::PlaceModifierAdded { place: at, ref modifier, .. }
        | WorldEvent::PlaceModifierRemoved { place: at, ref modifier, .. } => {
            if !mode.is_developer() {
                return None;
            }
            let name = match at {
                gsg_core::ModifierPlace::Province(p) => place(p),
                gsg_core::ModifierPlace::State(s) => {
                    format!("{} ({})", world.state(s).map_or("?", |s| s.name.as_str()), s.0)
                }
            };
            let kind = match *e {
                WorldEvent::PlaceModifierAdded { until_day: None, .. } => "added_forever",
                WorldEvent::PlaceModifierAdded { .. } => "added",
                WorldEvent::PlaceModifierRemoved { expired: true, .. } => "expired",
                _ => "removed",
            };
            let days = match *e {
                WorldEvent::PlaceModifierAdded { until_day, .. } => {
                    until_day.map(|d| d.saturating_sub(world.clock().day_index()))
                }
                _ => None,
            };
            modifier_note(world, kind, &name, modifier, days, mode)
        }
        // M7d-2: 施設のレベル (開発者モードのログだけ)。
        WorldEvent::BuildingChanged { place: at, ref building, from, to } => {
            if !mode.is_developer() {
                return None;
            }
            let name = match at {
                gsg_core::ModifierPlace::Province(p) => place(p),
                gsg_core::ModifierPlace::State(s) => {
                    format!("{} ({})", world.state(s).map_or("?", |s| s.name.as_str()), s.0)
                }
            };
            format!("{name}の施設 {building} がレベル {from} から {to} になりました")
        }
        // M5a Step 4: 遷都 (本来の首都を失った陣営の臨時首都ができた・移った) と、本来の首都の奪還 (臨時首都が消えた)。
        WorldEvent::TemporaryCapitalChanged { realm: r, to, .. } => {
            let name = realm(r);
            match to {
                Some(p) => ui::loc::tf(
                    "temporary_capital.moved",
                    "{realm}が{province}へ遷都しました（臨時首都）",
                    &[("realm", &name), ("province", &place(p))],
                ),
                None if temporary_capital_recaptured(world, r) => {
                    ui::loc::tf("temporary_capital.restored", "{realm}が本来の首都を奪還しました", &[("realm", &name)])
                }
                None => ui::loc::tf("temporary_capital.lost", "{realm}は臨時首都を失いました", &[("realm", &name)]),
            }
        }
        // M6: 外交 (同盟・包囲網)。開発者モードは日本語固定で内部 ID 入り、プレイヤーモードは表示言語の表を引く。
        WorldEvent::AllianceProposed { from, to, expires_day } => {
            let days = expires_day.saturating_sub(world.clock().day_index()).to_string();
            ln(mode, "note.alliance.proposed", "{from}が{to}に同盟を提案しました（あと {days} 日）", &[("from", &realm(from)), ("to", &realm(to)), ("days", &days)])
        }
        WorldEvent::AllianceAnswered { from, to, accepted, reason } => {
            let why = match mode {
                UiMode::Developer => reason.text_ja().to_string(),
                UiMode::Player => ui::diplomacy::reason_text(reason),
            };
            let args = [("from", realm(from)), ("to", realm(to)), ("reason", why)];
            let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
            if accepted {
                ln(mode, "note.alliance.accepted", "{to}が{from}の同盟を受諾しました（{reason}）", &args)
            } else {
                ln(mode, "note.alliance.refused", "{to}が{from}の同盟を拒否しました（{reason}）", &args)
            }
        }
        WorldEvent::AllianceFormed { a, b } => {
            ln(mode, "note.alliance.formed", "{a}と{b}が同盟を結びました", &[("a", &realm(a)), ("b", &realm(b))])
        }
        WorldEvent::AllianceBroken { a, b, by } => {
            let other = if by == a { b } else { a };
            ln(mode, "note.alliance.broken", "{by}が{other}との同盟を破棄しました", &[("by", &realm(by)), ("other", &realm(other))])
        }
        WorldEvent::AllianceCallToArms { ally, defender, attacker } => ln(
            mode,
            "note.alliance.call_to_arms",
            "{ally}が同盟国の{defender}を守るため、{attacker}に参戦しました",
            &[("ally", &realm(ally)), ("defender", &realm(defender)), ("attacker", &realm(attacker))],
        ),
        WorldEvent::CoalitionJoined { realm: r, target } => {
            ln(mode, "note.coalition.joined", "{realm}が{target}への包囲網に加わりました", &[("realm", &realm(r)), ("target", &realm(target))])
        }
        WorldEvent::CoalitionLeft { realm: r, target, reason } => {
            let why = match reason {
                gsg_core::CoalitionLeaveReason::Voluntary => String::new(),
                gsg_core::CoalitionLeaveReason::Peace => ln(mode, "note.coalition.left_peace", "（講和）", &[]),
                gsg_core::CoalitionLeaveReason::Disqualified => ln(mode, "note.coalition.left_disqualified", "（資格喪失）", &[]),
            };
            ln(mode, "note.coalition.left", "{realm}が{target}への包囲網から抜けました{why}", &[("realm", &realm(r)), ("target", &realm(target)), ("why", &why)])
        }
        WorldEvent::CoalitionDissolved { target } => {
            ln(mode, "note.coalition.dissolved", "{target}への包囲網が解散しました", &[("target", &realm(target))])
        }
        WorldEvent::CoalitionWarTriggered { member, target, initiator, defensive } => {
            let (m, t, i) = (realm(member), realm(target), realm(initiator));
            let args = [("member", m.as_str()), ("target", t.as_str()), ("initiator", i.as_str())];
            if defensive {
                ln(mode, "note.coalition.war_defensive", "{initiator}が包囲網の加盟国に宣戦したため、{member}が包囲網として参戦しました", &args)
            } else {
                ln(mode, "note.coalition.war_offensive", "{initiator}が{target}に宣戦したため、包囲網の{member}が参戦しました", &args)
            }
        }
        // AI の不具合の目印 (コアの英日併記のエラー文を含む) なので開発者モードだけ。
        WorldEvent::AiCommandFailed { realm: r, ref reason } => match mode {
            UiMode::Developer => format!("{}の AI のコマンドが拒否されました: {reason}", realm(r)),
            UiMode::Player => return None,
        },
        _ => return None,
    })
}

/// 臨時首都が消えた理由が本来の首都の奪還か (そうでなければ全土を失った)。
fn temporary_capital_recaptured(world: &World, realm: RealmId) -> bool {
    world.original_capital(realm).and_then(|c| world.province(c)).is_some_and(|p| p.controller == Some(realm))
}

/// 修正値の付与・解除の 1 行通知。`kind` は `added` / `added_forever` / `removed` / `expired`。
/// シナリオの文言の表に `modifier.<id>.<kind>` があればそれを使う (`{realm}` `{name}` `{days}` を置き換える)。
/// 無ければ共通の文言で、修正値の表示名 (`modifier.<id>`) を「」で挟む。
fn modifier_note(world: &World, kind: &str, realm: &str, id: &str, days: Option<u64>, mode: UiMode) -> String {
    let name = ui::breakdown::modifier_name(world, id);
    let d = days.map(|d| d.to_string()).unwrap_or_default();
    let args = [("realm", realm), ("name", name.as_str()), ("days", d.as_str())];
    let custom = ui::loc::tf(&format!("modifier.{id}.{kind}"), "", &args);
    let text = if !custom.is_empty() {
        custom
    } else {
        let a = &args[..];
        match kind {
            "added" => ln(mode, "note.modifier.added", "{realm}に「{name}」が発生しました（{d}日間）", &[("realm", realm), ("name", name.as_str()), ("d", d.as_str())]),
            "added_forever" => ln(mode, "note.modifier.added_forever", "{realm}に「{name}」が発生しました", a),
            "expired" => ln(mode, "note.modifier.expired", "{realm}の「{name}」が期限切れで終わりました", a),
            _ => ln(mode, "note.modifier.removed", "{realm}の「{name}」が解除されました", a),
        }
    };
    match mode {
        UiMode::Developer => format!("{text} [{id}]"),
        UiMode::Player => text,
    }
}

/// プレイヤーモードの移動命令エラー通知 (内部 ID や英文を含むコアのメッセージは使わない)。
fn player_move_error_text(
    world: &World,
    unit_owner: Option<RealmId>,
    e: &gsg_core::CommandError,
    to: ProvinceId,
) -> String {
    use gsg_core::CommandError;
    let place = ui::province_display(world, to, UiMode::Player);
    match e {
        CommandError::ReservedProvince => ui::loc::t("move.err.sea", "海域へは移動できません"),
        CommandError::UnknownProvince(_) => ui::loc::t("move.err.unreachable", "そこへは移動できません"),
        CommandError::NoPath { .. } => {
            let Some(p) = world.province(to) else {
                return ui::loc::t("move.err.unreachable", "そこへは移動できません");
            };
            if p.kind.is_water() {
                ui::loc::tf("move.err.water", "{place}は海域のため移動できません", &[("place", &place)])
            } else if p.kind == ProvinceKind::Impassable {
                ui::loc::tf("move.err.impassable", "{place}は通行不可のため移動できません", &[("place", &place)])
            } else if let Some(owner) = unit_owner.filter(|&r| !world.can_enter(r, to)) {
                let holder = p.controller.unwrap_or_else(|| world.province_owner(to));
                if holder.0 != 0 && !world.same_top_realm(owner, holder) && !world.at_war(owner, holder) {
                    let top_name = ui::realm_display(world, world.top_realm(holder), UiMode::Player);
                    ui::loc::tf("move.err.not_at_war", "{top_name}とは交戦していないため{place}へ進入できません", &[("top_name", &top_name), ("place", &place)])
                } else {
                    ui::loc::tf("move.err.no_entry", "{place}へは進入できません", &[("place", &place)])
                }
            } else {
                ui::loc::tf("move.err.no_route", "{place}へは移動できません（通行できる経路がありません）", &[("place", &place)])
            }
        }
        _ => ui::loc::t("move.err.generic", "移動を指示できませんでした"),
    }
}

/// `dir` のシナリオの文言の表 (`loc/<lang>.json`) を読む。ファイルが無ければ空。読めなければ理由をコンソールへ出して空にする。
/// `announce` なら項目数も 1 行出す (起動時だけ)。
fn load_loc_table(dir: Option<&Path>, lang: Lang, console: &mut Console, announce: bool) -> Arc<BTreeMap<String, String>> {
    let Some(dir) = dir else {
        return Arc::default();
    };
    match ui::loc::load_scenario_loc(dir, lang) {
        Ok(table) => {
            if announce && !table.is_empty() {
                console.push(LogKind::Info, format!("文言の表: {} 項目", table.len()));
            }
            Arc::new(table)
        }
        Err(e) => {
            console.push(LogKind::Error, format!("文言の表を読めません: {e}"));
            Arc::default()
        }
    }
}

struct GsgApp {
    world: World,
    assets_dir: Option<PathBuf>,
    /// 再読み込みごとの世代番号 (`ui::gfx::sync_root` がキャッシュ更新を判定するのに使う)。
    gfx_generation: u64,
    camera: Camera2D,
    console: Console,
    hovered: ProvinceId,
    selected: ProvinceId,
    gpu_stats: GpuStats,
    /// 通知済みの ID テクスチャ寸法超過 (`gpu_stats.id_tex_oversized` との差分で 1 回だけ警告する)。
    reported_oversized_tex: Option<((u32, u32), u32)>,
    gpu_ready: bool,
    tick_driver: TickDriver,
    pathfinder: Pathfinder,
    show_adjacency_overlay: bool,
    active_path: Option<ActivePathOverlay>,
    /// 現在のマップモード (表示状態。`World` には持たせない)。
    map_mode: MapView,
    /// M7b: 外交マップの中心に選んだ国 (`None` = 自国)。
    diplomacy_pick: Option<RealmId>,
    /// M7b: 外交マップの内容 (関係か領土が変わったときだけ作り直す)。
    diplomacy_scene: Scene,
    /// M7b: 外交マップの凡例の開閉 (`None` = 画面の大きさに合わせる)。
    diplomacy_legend: Option<bool>,
    /// 選択中のユニット (複数可。表示状態で、プロヴィンス選択とは独立)。
    selection: UnitSelection,
    /// マップ上の範囲選択 (長押し + ドラッグ、または Shift + ドラッグ) の途中経過。
    box_gesture: BoxGesture,
    /// 直近フレームのマップ描画矩形 (テストでスクリーン座標を求めるのに使う)。
    last_map_rect: egui::Rect,
    /// 表示モード (プレイヤー / 開発者)。表示状態であり `World` には持たせない。
    ui_mode: UiMode,
    /// 対局の進行フェーズ (国選択 / プレイ)。表示状態。
    phase: Phase,
    /// 操作する陣営 (最上位 Realm。`None` = 観戦・未選択)。AI 担当かどうかは `World` の `ai_realms` が持つ。
    player: Option<RealmId>,
    /// 国選択画面で選んでいる陣営。
    nation_choice: Option<RealmId>,
    /// 1 行ログと履歴に出す通知 (古い順)。
    notices: VecDeque<Notice>,
    /// 履歴ポップアップを開いているか。
    log_open: bool,
    /// 左中の部隊パネルを手動で開いているか。
    army_panel_open: bool,
    /// 外交の窓の見てきたページ (空なら閉じている)。表示だけの状態。
    diplomacy_nav: DipNav,
    /// M7d-1: 日数のかかる仕事の窓のページと、前回開いたタブ (表示だけの状態)。
    project_nav: ProjectNav,
    /// M4b-2: 政策 (決定) ポップアップを開いているか。
    decisions_open: bool,
    /// M4b-2: 対局のリプレイの記録 (外部から入ったコマンドだけを載せる)。
    replay: Option<gsg_core::ReplayRecorder>,
    /// 記録を始めた (区切った) ときの `data_hash`。再読み込みで変わったら記録を区切る。
    replay_data_hash: u64,
    /// 区切る前の記録。
    replay_previous: Option<gsg_core::ReplayLog>,
    /// M4b-2: 「あとで決める」にした出来事 (保留 ID)。
    events_later: std::collections::BTreeSet<u32>,
    /// メニューを開いているか。
    menu_open: bool,
    /// メニューに出すセーブ一覧 (開いたときと保存したときに更新)。
    menu_saves: Vec<SaveEntry>,
    /// 確認ダイアログ (宣戦布告・やり直し)。
    confirm: Option<Confirm>,
    /// 終局画面の状態。
    end_screen: EndScreen,
    /// 「移動先を選ぶ」の最中か (次の左クリック / タップを移動先にする)。
    move_pick: bool,
    /// 時間を進める直前に控えた、自陣営のユニット ID (壊滅の通知が自陣営のものか判定する)。
    player_units: BTreeSet<UnitId>,
    /// セーブファイルを置くフォルダ (`saves/`)。
    saves_dir: PathBuf,
    /// 画面キャプチャ (`--capture-dir`) の進行。
    capture: Option<capture::Capture>,
    /// UI 倍率 (メニュー「表示」)。GUI だけの状態で `WorldSave` には保存しない。
    ui_scale: UiScale,
    /// 表示言語の選び方 (メニュー「言語」。`prefs` に残す。`WorldSave` には保存しない)。
    lang_pref: LangPref,
    /// いまの表示言語 (`lang_override` > `lang_pref` > OS / ブラウザの言語)。表示専用で `World` には持たせない。
    lang: Lang,
    /// 起動時の指定 (`--lang` / URL の `#en` `#ja`)。メニューで言語を選んだら外す。
    lang_override: Option<Lang>,
    /// シナリオの文言の表 (`<assets>/loc/<lang>.json`)。`ui::loc::set_active` へ毎フレーム渡す。
    loc_table: Arc<BTreeMap<String, String>>,
    /// 切り替えられる同梱シナリオの名前 (Web 版だけ。起動時と `reload_loc_table` で読み直す)。
    web_titles: Option<[ui::scenario_title::ScenarioTitle; 3]>,
    /// 実際に `Context::set_zoom_factor` へ反映済みの倍率 (起動時は 100% 扱いで何もしない。キャプチャ時の `pixels_per_point` を壊さない)。
    applied_ui_scale: Option<UiScale>,
    /// 表示中のトースト。
    toast: Option<ToastState>,
    /// 次フレームでトーストにする通知 (本文, エラーか)。
    toast_pending: Option<(String, bool, session::ToastKind)>,
    /// 圧縮レイアウトで左パネルに出す側 (直近にタップした方)。
    left_focus: LeftFocus,
    /// 左パネル優先側の判定に使う、直近フレームの (選択県, 選択ユニット)。
    left_seen: (ProvinceId, Vec<UnitId>),
    /// 宣戦・戦闘開始・自領喪失時に自動一時停止するか。
    auto_pause: bool,
    /// 「ゲームを終了」が承認された (`update_frame` が `ViewportCommand::Close` を送る)。
    quit_requested: bool,
    /// 終局・敗北時の「結果を共有」モーダル状態。
    share_card: Option<share::ShareCardState>,
    /// UI Rev4 Step 2: 統一インスペクトカード (固定したページの履歴とホバーのプレビュー。表示状態でセーブには入れない)。
    inspect: ui::inspect::Inspect,
    /// 出来事の窓が出た時刻 `(出来事の ID, 時刻)`。出た直後の Space を無視する間 (`theme::EVENT_SPACE_GUARD_SECS`) の判定に使う。
    event_modal_since: Option<(u32, f64)>,
    /// ロード・やり直し・対局開始の時点で既に待っていた出来事の ID。それらの窓が開いても出来事のベルは鳴らさない
    /// (ベルは「対局中に新しく届いた」知らせ)。回答済み・期限切れになった ID は毎フレーム外す。
    event_bell_muted: BTreeSet<u32>,
    /// M5c: 初回操作ガイド (表示状態と既読。既読は `prefs` に残し、セーブには入れない)。
    guide: ui::guide::GuideState,
    /// 効果音 (UI だけの状態。設定は `prefs` に残し、セーブ・`World` には入れない)。
    audio: audio::Audio,
}

/// 起動時の引数から決まる設定。
#[derive(Clone, Debug, Default)]
struct Startup {
    /// `--player <TAG>`: 国選択を飛ばして、その陣営で始める。
    player_tag: Option<String>,
    /// セーブフォルダ (`<cwd>/saves`)。
    saves_dir: PathBuf,
    /// `--capture-dir <dir>`: 主要画面の PNG をそのフォルダへ書き出して終了する (レビュー用)。
    capture_dir: Option<PathBuf>,
    /// キャプチャ中の失敗をプロセス終了コードへ伝える枠。
    capture_error: Arc<Mutex<Option<String>>>,
    /// `--lang <ja|en>` (Web は URL の `#ja` / `#en`): 保存した設定・OS の言語より優先する表示言語。
    lang_override: Option<Lang>,
}

impl GsgApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        assets: Result<PathBuf, String>,
        initial_selected: Option<ProvinceId>,
        ui_mode: UiMode,
        startup: Startup,
    ) -> Self {
        // ホワイトベースのライトテーマとデザイントークンを適用 (OS のダークモード設定に左右されない)。
        theme::apply(&cc.egui_ctx);
        let mut ui_mode = ui_mode;

        let mut console = Console::default();
        // 表示言語: 起動時の指定 > 保存した選び方 > OS / ブラウザの言語。シナリオの文言の表を読む前に決める。
        let lang_pref = prefs::lang_pref(&startup.saves_dir);
        let lang = ui::loc::resolve_lang(startup.lang_override, lang_pref, ui::loc::detect_system_lang());
        match ui::install_japanese_fonts(&cc.egui_ctx) {
            Some(p) => console.push(LogKind::Info, format!("日本語フォント: {}", p.display())),
            None => console.push(LogKind::Error, "日本語フォントが見つかりません (文字化けの可能性)"),
        }

        let custom_shader = assets.as_ref().ok().and_then(|dir| render::custom_shader(dir));

        let gpu_ready = match &cc.wgpu_render_state {
            Some(rs) => {
                render::init_with_shader(rs, custom_shader.as_deref());
                console.push(
                    LogKind::Info,
                    format!(
                        "wgpu: {:?} / ターゲット {:?}",
                        rs.adapter.get_info().backend,
                        rs.target_format
                    ),
                );
                true
            }
            None => {
                console.push(LogKind::Error, "wgpu レンダーステートがありません。マップを描画できません");
                false
            }
        };

        let (world, assets_dir) = match assets {
            Ok(dir) => match gsg_core::load_from_dir_with_warnings(&dir) {
                Ok((w, warnings)) => {
                    for warning in warnings {
                        console.push(LogKind::Info, format!("警告: {warning}"));
                    }
                    console.push(
                        LogKind::Success,
                        format!(
                            "読み込み完了: {} ({}×{}, 国 {}, ステート {}, プロヴィンス {})",
                            dir.display(),
                            w.map_width,
                            w.map_height,
                            w.realms.len() - 1,
                            w.states.len() - 1,
                            w.provinces.len() - 1
                        ),
                    );
                    (w, Some(dir))
                }
                Err(e) => {
                    console.push(LogKind::Error, format!("読み込み失敗: {e}"));
                    console.push(LogKind::Info, "データを修正して `reload` を実行してください");
                    // プレイヤーモードにはコンソールがなく原因が見えないので、開発者モードで起動する。
                    ui_mode = UiMode::Developer;
                    console.set_open(&cc.egui_ctx, true);
                    (World::empty([24, 48, 84]), Some(dir))
                }
            },
            Err(msg) => {
                console.push(LogKind::Error, msg);
                ui_mode = UiMode::Developer;
                console.set_open(&cc.egui_ctx, true);
                (World::empty([24, 48, 84]), None)
            }
        };

        let loc_table = load_loc_table(assets_dir.as_deref(), lang, &mut console, true);
        ui::loc::set_active(lang, &loc_table);
        #[cfg(target_arch = "wasm32")]
        crate::web::set_document_lang(lang.code(), false);

        let mut camera = Camera2D::default();
        camera.set_wrap(world.wrap_x, world.wrap_y);
        let selected = initial_selected
            .filter(|&id| id.0 != 0 && world.province(id).is_some())
            .unwrap_or(ProvinceId(0));

        // 陣営が 1 つも読めなかった (データ不備) ときは国選択を出さず、開発者モードの空の地図で起動する。
        let has_realms = world.realms.iter().any(|r| r.id.0 != 0 && r.parent.is_none());
        let guide_seen = prefs::guide_seen(&startup.saves_dir);
        // web で `pointer: coarse` (タッチが主な端末) なら、最初のカードからタッチ表記で、PC 表記へは戻さない。
        #[cfg(target_arch = "wasm32")]
        let coarse = crate::web::is_touch_device();
        #[cfg(not(target_arch = "wasm32"))]
        let coarse = false;
        let initial_input = if coarse { ui::guide::InputKind::Touch } else { ui::guide::InputKind::Pointer };
        // 効果音: 既定 (埋め込み) + シナリオの `data/sfx.json` で起動時に 1 度だけ合成する。
        // 画面キャプチャ (`--capture-dir`) は無音。出力先が開けなくても無音で続ける。
        let audio = Self::new_audio(&startup, assets_dir.as_deref(), &mut console);
        let mut app = Self {
            world,
            assets_dir,
            gfx_generation: 0,
            camera,
            console,
            hovered: ProvinceId(0),
            selected,
            gpu_stats: GpuStats::default(),
            reported_oversized_tex: None,
            gpu_ready,
            tick_driver: TickDriver::default(),
            pathfinder: Pathfinder::new(),
            show_adjacency_overlay: false,
            active_path: None,
            map_mode: MapView::default(),
            diplomacy_pick: None,
            diplomacy_scene: Scene::default(),
            diplomacy_legend: None,
            selection: UnitSelection::default(),
            box_gesture: BoxGesture::default(),
            last_map_rect: egui::Rect::NOTHING,
            ui_mode,
            phase: if has_realms { Phase::NationSelect } else { Phase::Playing },
            player: None,
            nation_choice: None,
            notices: VecDeque::new(),
            log_open: false,
            army_panel_open: false,
            diplomacy_nav: DipNav::default(),
            project_nav: ProjectNav::default(),
            decisions_open: false,
            replay: None,
            replay_data_hash: 0,
            replay_previous: None,
            events_later: std::collections::BTreeSet::new(),
            menu_open: false,
            menu_saves: Vec::new(),
            confirm: None,
            end_screen: EndScreen::None,
            move_pick: false,
            player_units: BTreeSet::new(),
            saves_dir: startup.saves_dir,
            capture: startup.capture_dir.map(|dir| capture::Capture::new(dir, startup.capture_error)),
            ui_scale: UiScale::default(),
            lang_pref,
            lang,
            lang_override: startup.lang_override,
            loc_table,
            web_titles: None,
            applied_ui_scale: Some(UiScale::default()),
            toast: None,
            toast_pending: None,
            left_focus: LeftFocus::default(),
            left_seen: (ProvinceId(0), Vec::new()),
            auto_pause: true,
            quit_requested: false,
            share_card: None,
            inspect: ui::inspect::Inspect::default(),
            event_modal_since: None,
            event_bell_muted: BTreeSet::new(),
            guide: ui::guide::GuideState { seen: guide_seen, input: initial_input, coarse, ..Default::default() },
            audio,
        };
        app.reload_web_titles();
        app.nation_choice = app.top_realms().first().copied();
        if let Some(tag) = startup.player_tag {
            match app.find_top_realm(&tag) {
                Some(realm) => app.begin_match(Some(realm)),
                None => {
                    app.console.push(LogKind::Error, format!("`--player` の国タグ `{tag}` は存在しません"));
                    app.notify(ui::loc::tf("start.tag_missing", "指定した陣営 ({tag}) が見つかりません。陣営を選んでください", &[("tag", &tag)]), true);
                }
            }
        }
        app
    }

    /// 効果音の再生口を作る (パラメータの読み込み・合成・出力先を開く)。注意書きはコンソールへ 1 行ずつ出す。
    fn new_audio(startup: &Startup, assets_dir: Option<&Path>, console: &mut Console) -> audio::Audio {
        // シナリオに `data/sfx.json` があれば項目ごとに上書きする (無ければ埋め込みの既定のまま)。
        let user_json = assets_dir
            .map(|d| d.join("data").join("sfx.json"))
            .filter(|p| gsg_core::vfs::is_file(p))
            .and_then(|p| match gsg_core::vfs::read_to_string(&p) {
                Ok(text) => Some(text),
                Err(e) => {
                    console.push(LogKind::Error, format!("効果音: {} を読めません ({e})。既定の音を使います", p.display()));
                    None
                }
            });
        let loaded = audio::params::load(user_json.as_deref());
        let mut log = loaded.log.clone();
        let bank = if user_json.is_some() {
            // 音声ファイル (`"file"`) の基準はシナリオの `data/`。読めないファイルは合成音のまま (理由が `log` に 1 行)。
            let data_dir = assets_dir.map(|d| d.join("data"));
            std::sync::Arc::new(audio::SfxBank::build(&loaded, data_dir.as_deref(), &mut log))
        } else {
            audio::SfxBank::shared_default()
        };
        for line in log {
            console.push(LogKind::Info, line);
        }
        let backend: Box<dyn audio::AudioBackend> = if startup.capture_dir.is_some() {
            Box::new(audio::NoopBackend)
        } else {
            let (backend, note) = audio::open_default_backend();
            if let Some(note) = note {
                console.push(LogKind::Info, note);
            }
            backend
        };
        audio::Audio::new(backend, bank, prefs::audio_settings(&startup.saves_dir))
    }

    fn map_size(&self) -> (u32, u32) {
        (self.world.map_width.max(1), self.world.map_height.max(1))
    }

    /// コマンド実行 (HUD ボタン / ショートカット共通)。結果はコンソールへログ。
    fn run_line(&mut self, line: &str) {
        let outcome = self.console.submit_recording(line, &mut self.world, self.selected, self.replay.as_mut());
        self.handle_submit_outcome(outcome);
    }

    /// コンソール実行結果の後処理 (`AppCommand` の実行・経路探索・経路の自動再計算)。
    fn handle_submit_outcome(&mut self, outcome: SubmitOutcome) {
        if let Some(cmd) = outcome.app_cmd {
            // コンソール経由は成功メッセージも表示する。
            self.run_app_command(cmd, true);
        }
        match outcome.path_cmd {
            Some(PathOverlayCmd::Find { from, to, same_owner }) => {
                self.find_and_show_path(from, to, same_owner);
            }
            Some(PathOverlayCmd::Clear) => {
                let had = self.active_path.take().is_some();
                self.console.push(
                    LogKind::Success,
                    if had { "経路表示を消去しました" } else { "表示中の経路はありません" },
                );
            }
            None => {}
        }
        if outcome.territory_changed {
            self.recompute_active_path();
        }
    }

    fn find_and_show_path(&mut self, from: ProvinceId, to: ProvinceId, same_owner: bool) {
        let (result, elapsed) = compute_path(&mut self.pathfinder, &self.world, from, to, same_owner);
        let cond = if same_owner { " [same_owner]" } else { "" };
        match &result {
            Some(r) => self.console.push(
                LogKind::Success,
                format!(
                    "経路 {from} → {to}{cond}: 通過 {} プロヴィンス / 総コスト {} / 計算 {} µs",
                    r.provinces.len(),
                    r.total_cost,
                    elapsed.as_micros()
                ),
            ),
            None => self.console.push(
                LogKind::Error,
                format!("経路 {from} → {to}{cond}: 到達できません (計算 {} µs)", elapsed.as_micros()),
            ),
        }
        self.active_path = Some(ActivePathOverlay {
            from,
            to,
            same_owner,
            result,
        });
    }

    /// 領土変更 (setowner / setcontroller / annex / reload) 後に保持中の経路を同条件で再計算する。
    fn recompute_active_path(&mut self) {
        let Some(active) = self.active_path.as_mut() else {
            return;
        };
        let (result, elapsed) =
            compute_path(&mut self.pathfinder, &self.world, active.from, active.to, active.same_owner);
        if result == active.result {
            return;
        }
        let msg = match &result {
            Some(r) => format!(
                "経路を再計算: {} → {} 通過 {} プロヴィンス / 総コスト {} / 計算 {} µs",
                active.from,
                active.to,
                r.provinces.len(),
                r.total_cost,
                elapsed.as_micros()
            ),
            None => format!("経路を再計算: {} → {} は到達できなくなりました", active.from, active.to),
        };
        active.result = result;
        self.console.push(LogKind::Info, msg);
    }

    /// `AppCommand` を実行する。成功メッセージは `log_success` のときだけコンソールへ出し、
    /// 失敗は常に赤ログにする (HUD ボタン / ショートカットの時間系は成功時に何も出さない)。
    fn run_app_command(&mut self, cmd: AppCommand, log_success: bool) {
        match self.execute_app_command(cmd) {
            Ok(msg) if log_success => self.console.push(LogKind::Success, msg),
            Ok(_) => {}
            Err(e) => self.console.push(LogKind::Error, e),
        }
    }

    /// `AppCommand` の実体。成功時はユーザー向けメッセージを返す。
    fn execute_app_command(&mut self, cmd: AppCommand) -> Result<String, String> {
        match cmd {
            AppCommand::SetMapMode(mode) => {
                // 外交マップは、開くたびに自国を中心にして始める。
                if self.map_mode != mode {
                    self.diplomacy_pick = None;
                    // ほかのモードを出していた間の領土の変化は、外交マップの内容に入っていない。
                    self.diplomacy_scene.invalidate();
                }
                self.map_mode = mode;
                Ok(format!("マップモードを {} に変更しました", mode.as_str()))
            }
            AppCommand::SetPaused(paused) => Ok(self.set_paused(paused)),
            AppCommand::TogglePause => {
                let paused = !self.tick_driver.paused;
                Ok(self.set_paused(paused))
            }
            AppCommand::SetSpeed(speed) => self.set_speed(speed),
            AppCommand::Tick(n) => {
                if n == 0 {
                    return Ok("0 ティック (変更なし)".to_string());
                }
                self.snapshot_player_units();
                let events = self.world.step_n(n).map_err(|e| e.to_string())?;
                self.report_tick_events(&events);
                Ok(format!(
                    "{} ティック進めました → {}",
                    n,
                    self.world.format_datetime()
                ))
            }
            AppCommand::ReloadData => self.reload_data(),
            AppCommand::SaveReplay => self.save_replay(),
            AppCommand::ToggleDevMode => {
                self.ui_mode = self.ui_mode.toggled();
                let text = ui::loc::tf("mode.switched", "{mode}に切り替えました", &[("mode", &self.ui_mode.label())]);
                self.notify(text.clone(), false);
                Ok(text)
            }
        }
    }

    fn set_paused(&mut self, paused: bool) -> String {
        if self.tick_driver.paused == paused {
            return format!(
                "既に{}です (変更なし)",
                if paused { "一時停止中" } else { "再生中" }
            );
        }
        self.tick_driver.paused = paused;
        if paused { "一時停止しました" } else { "再生を開始しました" }.to_string()
    }

    fn set_speed(&mut self, speed: u8) -> Result<String, String> {
        if !(MIN_SPEED..=MAX_SPEED).contains(&speed) {
            return Err(format!("速度 {speed} は範囲外です ({MIN_SPEED}..={MAX_SPEED})"));
        }
        if self.tick_driver.speed == speed {
            return Ok(format!("速度は既に {speed} です (変更なし)"));
        }
        self.tick_driver.speed = speed;
        Ok(format!("速度を {speed} に変更しました"))
    }

    /// `assets/` を再読み込みする (Staging: 失敗時は `World` を一切変更しない)。tick は引き継がれる。
    fn reload_data(&mut self) -> Result<String, String> {
        let dir = self
            .assets_dir
            .clone()
            .ok_or("再読み込みには assets ディレクトリが必要です")?;
        match self.world.reload_from_dir_with_warnings(&dir) {
            Ok((_events, warnings)) => {
                for warning in warnings {
                    self.console.push(LogKind::Info, format!("警告: {warning}"));
                }
                self.reload_loc_table(false);
                self.diplomacy_scene.invalidate();
                self.mute_bell_for_restored_event();
                self.gfx_generation = self.gfx_generation.wrapping_add(1);
                self.validate_ids();
                self.recompute_active_path();
                // M4b-2: データが変わったら同じログでは再生できないので、記録を区切る。
                if self.replay.is_some() && self.world.data_hash() != self.replay_data_hash {
                    self.cut_replay("データ (data_hash) が変わった");
                }
                Ok("データを再読み込みしました".to_string())
            }
            Err(e) => Err(format!("再読み込みに失敗しました: {}", ui::error_chain(&e))),
        }
    }

    fn change_speed(&mut self, delta: i8) {
        let current = self.tick_driver.speed;
        let next = current.saturating_add_signed(delta).clamp(MIN_SPEED, MAX_SPEED);
        if next != current {
            self.run_app_command(AppCommand::SetSpeed(next), false);
        }
    }

    /// 実時間に応じてティックを進める (自動進行はコンソールへログしない)。
    fn step_clock(&mut self, now: Instant) {
        let unit = self.world.clock().tick_unit;
        let ticks = self.tick_driver.step(now, unit);
        if ticks > 0 {
            self.run_app_command(AppCommand::Tick(ticks), false);
        }
    }

    /// プレイヤーモードに切り替わったらコンソールを閉じる (コンソールは開発者モード専用)。
    fn close_console_unless_developer(&mut self, ctx: &egui::Context) {
        if !self.ui_mode.is_developer() && self.console.open {
            self.console.set_open(ctx, false);
        }
    }

    fn set_map_mode(&mut self, mode: impl Into<MapView>) {
        let mode = mode.into();
        if self.map_mode == mode {
            return;
        }
        self.run_app_command(AppCommand::SetMapMode(mode), true);
    }

    /// reload 後に存在しなくなった ID を解除し、マップのラップ設定も同期する。
    fn validate_ids(&mut self) {
        self.camera.set_wrap(self.world.wrap_x, self.world.wrap_y);
        if self.world.province(self.selected).is_none() {
            self.selected = ProvinceId(0);
        }
        if self.world.province(self.hovered).is_none() {
            self.hovered = ProvinceId(0);
        }
        self.validate_selection();
    }

    /// 解散・リロードで存在しなくなった選択ユニットを外す。
    fn validate_selection(&mut self) {
        let world = &self.world;
        self.selection.retain(|id| world.unit(id).is_some());
        if self.selection.is_empty() {
            self.move_pick = false;
        }
    }

    /// マーカーの左クリック: そのプロヴィンスにいる命令可能な (なければ全員) ユニットをすべて選ぶ。
    /// `additive` が真 (`Shift` / `Ctrl` 押下時) なら現在の選択へ追加する。プロヴィンス選択は変えない。
    fn click_unit_marker(&mut self, units: &[UnitId], additive: bool) {
        let own: Vec<UnitId> = units
            .iter()
            .copied()
            .filter(|&u| self.can_command_unit(u))
            .collect();
        let chosen = if own.is_empty() { units.to_vec() } else { own };
        if chosen.is_empty() {
            return;
        }
        if chosen.iter().any(|&u| self.can_command_unit(u)) {
            self.ui_sfx(audio::Sfx::Select);
        }
        if additive {
            self.selection.add_many(chosen);
        } else {
            self.selection.set_many(chosen);
        }
        self.move_pick = false;
    }

    /// 選択中のユニットすべてへ移動を命令する (右クリック・「移動先を選ぶ」後のタップ): ユニットごとに
    /// `SimCommand::MoveUnit` を送る。自陣営でないユニットには命令しない (開発者モードを除く)。
    ///
    /// コンソールにはユニットごとのコアのメッセージ (内部 ID つき) を出す。1 行ログは、1 部隊ならその結果を、
    /// 複数なら「3 部隊が○○へ移動を開始（1 部隊は移動不可）」のように 1 行にまとめ、表示モードに合わせた文面にする。
    fn order_selected_units_move(&mut self, to: ProvinceId) {
        let ids: Vec<UnitId> = self.selection.ids().to_vec();
        if ids.is_empty() {
            return;
        }
        self.move_pick = false;
        let commandable: Vec<UnitId> = ids.iter().copied().filter(|&u| self.can_command_unit(u)).collect();
        if commandable.is_empty() {
            self.notify(ui::loc::t("order.foreign", "他国のユニットには命令できません"), true);
            return;
        }
        let developer = self.ui_mode.is_developer();
        let mut started = 0usize;
        // 移動を始めなかった数 (命令できない・経路がない・すでにそこにいる)。
        let mut not_started = ids.len() - commandable.len();
        let mut first_error: Option<String> = None;
        let mut last_ok_text: Option<String> = None;
        for &unit in &commandable {
            match self.apply_sim(SimCommand::MoveUnit { unit, to }) {
                Ok(result) => {
                    let eta_ticks = self.world.unit_eta_ticks(unit);
                    let dev_eta = eta_ticks
                        .map(|n| format!(" — 到着見込み あと {n} tick"))
                        .unwrap_or_default();
                    let player_eta = eta_ticks
                        .map(|n| {
                            ui::loc::tf("order.eta", " — 到着見込み あと {eta}", &[("eta", &ui::format_duration(n, self.world.clock().tick_unit))])
                        })
                        .unwrap_or_default();
                    let log_text = format!("{}{dev_eta}", result.message);
                    self.console.push(LogKind::Success, log_text.clone());
                    if self.world.unit(unit).is_some_and(|u| u.movement.is_some()) {
                        started += 1;
                        last_ok_text = Some(if developer {
                            log_text
                        } else {
                            ui::loc::tf("order.moving", "{place}へ移動を開始しました{eta}", &[("place", &ui::province_display(&self.world, to, self.ui_mode)), ("eta", &player_eta)])
                        });
                    } else {
                        not_started += 1;
                        last_ok_text = Some(if developer { log_text } else { ui::loc::t("order.stopped", "移動を中止しました") });
                    }
                }
                Err(e) => {
                    let log_text = ui::error_chain(&e);
                    self.console.push(LogKind::Error, log_text.clone());
                    not_started += 1;
                    let unit_owner = self.world.unit(unit).map(|u| u.owner);
                    first_error.get_or_insert(if developer {
                        log_text
                    } else {
                        player_move_error_text(&self.world, unit_owner, &e, to)
                    });
                }
            }
        }
        // 移動命令が 1 部隊でも通ったら、上がる 2 音 (拒否は下の `notify` が低い 2 音で知らせる)。
        if started > 0 {
            self.ui_sfx(audio::Sfx::MoveOrder);
        }
        // 1 部隊だけを命令した場合は、従来どおりその結果をそのまま出す。
        if ids.len() == 1 {
            match (last_ok_text, first_error) {
                (Some(text), _) => self.notify(text, false),
                (None, Some(text)) => self.notify(text, true),
                (None, None) => {}
            }
            return;
        }
        let place = ui::province_display(&self.world, to, self.ui_mode);
        if started > 0 {
            let mut text = ui::loc::tf("order.multi_started", "{n} 部隊が{place}へ移動を開始", &[("n", &started.to_string()), ("place", &place)]);
            if not_started > 0 {
                text.push_str(&ui::loc::tf("order.multi_blocked", "（{n} 部隊は移動不可）", &[("n", &not_started.to_string())]));
            }
            self.notify(text, false);
        } else {
            let error = first_error.is_some();
            let reason = first_error.unwrap_or_else(|| ui::loc::t("order.stopped", "移動を中止しました"));
            self.notify(ui::loc::tf("order.multi_failed", "{reason}（{n} 部隊）", &[("reason", &reason), ("n", &not_started.to_string())]), error);
        }
    }

    /// マップ非フォーカス時のキーボードショートカット。
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // コンソール入力欄などがキーボードを使っている間は一切反応しない。
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (k1, k2, k3, k4, reset) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Num1),
                i.key_pressed(egui::Key::Num2),
                i.key_pressed(egui::Key::Num3),
                i.key_pressed(egui::Key::Num4),
                i.key_pressed(egui::Key::Home) || i.key_pressed(egui::Key::R),
            )
        });
        let space = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
        // F5 / F9 (クイックセーブ / クイックロード。どちらもメニューのボタンと同じ操作)。
        let f5 = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5));
        let f9 = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F9));
        if f5 && self.phase == Phase::Playing {
            self.quick_save();
        }
        if f9 {
            self.quick_load();
        }
        // Esc: 固定ポップオーバー → 確認 → インスペクトカード → 操作ガイド → メニュー → 外交 → 履歴 → 移動先の選択 → 範囲選択 → ユニット選択 → 部隊パネル → プロヴィンス選択。
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if ui::widgets::pinned_tip(ctx).is_some() {
                ui::widgets::close_pinned(ctx);
            } else if self.confirm.is_some() {
                self.confirm = None;
            } else if self.share_card.is_some() {
                self.share_card = None;
            } else if self.inspect.is_open() {
                self.inspect.close();
            } else if self.guide.page.is_some() {
                self.close_guide();
            } else if self.menu_open {
                self.menu_open = false;
            } else if self.diplomacy_nav.is_open() {
                self.diplomacy_nav.close();
            } else if self.project_nav.is_open() {
                self.project_nav.close();
            } else if self.decisions_open {
                self.decisions_open = false;
            } else if self.log_open {
                self.log_open = false;
            } else if self.move_pick {
                self.move_pick = false;
            } else if self.box_gesture != BoxGesture::Idle && self.box_gesture != BoxGesture::Ignored {
                // 範囲選択の途中の Esc は、その範囲選択だけを取りやめる。
                self.box_gesture.cancel();
            } else if !self.selection.is_empty() {
                self.selection.clear();
            } else if self.army_panel_open {
                self.army_panel_open = false;
            } else {
                self.selected = ProvinceId(0);
            }
        }
        // 国選択・終局画面・確認の間は、時間とマップモードのショートカットを受け付けない。
        if self.modal_active() {
            return;
        }
        // `+` / `-` は配列非依存に検出する (JIS: Shift+; / US: Shift+= / テンキー)。
        // 同一押下で Key と Text の両方が来ても 1 フレーム 1 段階だけ変える。
        let (plus, minus) = ctx.input(|i| {
            let text = |s: &str| i.events.iter().any(|e| matches!(e, egui::Event::Text(t) if t == s));
            (
                i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals) || text("+"),
                i.key_pressed(egui::Key::Minus) || text("-"),
            )
        });
        if space {
            self.run_app_command(AppCommand::TogglePause, false);
        }
        if plus && !minus {
            self.change_speed(1);
        } else if minus && !plus {
            self.change_speed(-1);
        }
        if k1 {
            self.set_map_mode(MapMode::Country);
        }
        if k2 {
            self.set_map_mode(MapMode::State);
        }
        if k3 {
            self.set_map_mode(MapMode::Province);
        }
        if k4 {
            self.set_map_mode(MapView::Diplomacy);
        }
        if reset {
            self.camera.reset();
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::H))
            && self.selection.ids().len() >= 2
        {
            self.selection.select_half();
            self.move_pick = false;
        }
    }

    pub(crate) fn attack_preview_at(&self, prov: ProvinceId) -> Option<hud::AttackPreview> {
        if prov.0 == 0 || self.world.province(prov).is_none_or(|p| p.kind != ProvinceKind::Land) {
            return None;
        }
        let mut own_strength = Fixed::ZERO;
        let mut attacker_side: Option<RealmId> = None;
        let mut attacker_owner: Option<RealmId> = None;
        let mut own_ids = Vec::new();
        for &id in self.selection.ids() {
            if !self.can_command_unit(id) {
                continue;
            }
            if let Some(u) = self.world.unit(id) {
                own_strength += u.strength;
                own_ids.push(id);
                attacker_side.get_or_insert_with(|| self.world.top_realm(u.owner));
                attacker_owner.get_or_insert(u.owner);
            }
        }
        let attacker = attacker_side?;
        if own_strength <= Fixed::ZERO {
            return None;
        }
        let mut enemy_strength = Fixed::ZERO;
        let mut enemy_ids = Vec::new();
        let mut defender_owner = None;
        for u in self.world.units_at(prov) {
            if self.world.at_war(attacker, u.owner) {
                enemy_strength += u.strength;
                enemy_ids.push(u.id);
                defender_owner.get_or_insert(u.owner);
            }
        }
        if enemy_strength <= Fixed::ZERO {
            return None;
        }
        // 必要兵力と見通しはコアの関数 (AI の局地攻撃の割り当てと同じ式) で求める。
        // 地形の防御補正と兵科の攻撃・防御倍率は実効補正 1 つにまとめる (M4d)。
        let bonus = self.world.attack_bonus(prov, &own_ids, &enemy_ids);
        Some(hud::AttackPreview {
            own_strength,
            enemy_strength,
            required: gsg_core::required_attack_strength_with(enemy_strength, bonus),
            outlook: gsg_core::attack_outlook_with(own_strength, enemy_strength, bonus),
            defender_bonus: bonus,
            attacker: attacker_owner.unwrap_or(attacker),
            defender: defender_owner,
            province: prov,
        })
    }

    /// CentralPanel: マップ描画と、マップに対するポインタ操作。
    fn map_panel(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::NONE.fill(theme::MAP_BG);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let mut rect = ui.max_rect();
            // 陣営選択のあいだは、地図全体をランチャー (左 + 安全領域) の右側に収めて見せる。
            if self.phase == Phase::NationSelect {
                let safe = theme::safe_insets(ui.ctx());
                let inset = (safe.left + ui::screens::launcher_inset(rect.size())).min(rect.width() * 0.7);
                rect.min.x += inset;
            }
            self.last_map_rect = rect;
            // FOCUSABLE を含めない: マップをクリックしてもキーボードフォーカスを奪わない。
            let response = ui.allocate_rect(rect, egui::Sense::CLICK | egui::Sense::DRAG);
            let ctx = ui.ctx().clone();
            let map_size = self.map_size();
            let has_map = self.world.map_width > 0 && self.world.map_height > 0;

            // 外交マップ: 時間進行で変わった関係をこのフレームの描画に反映する。
            if self.map_mode == MapView::Diplomacy {
                self.refresh_diplomacy_scene();
            }

            // ---- 入力ガード ----
            // `response.hovered()` は手前のウィンドウ (コンソール) や選択パネル・上部バーに
            // 覆われていると false になる。
            // なお `ctx.egui_wants_pointer_input()` は CentralPanel 自身へのホバーでも true に
            // なってしまうため使わず、他ウィジェットの操作中のみ除外する。
            let other_widget_using_pointer = ctx.egui_is_using_pointer() && !response.dragged();
            let pointer_on_map = response.hovered() && !other_widget_using_pointer;

            // 範囲選択 (長押し + ドラッグ / Shift + ドラッグ) のジェスチャを進める。
            let modal = self.modal_active();
            let box_enabled = has_map && !modal && !self.move_pick;
            let gesture = self.step_box_gesture(&ctx, &response, box_enabled);

            // ドラッグパン (マップ上で開始したドラッグのみ。範囲選択の待機完了後・範囲選択中はパンしない)。
            if response.dragged() && !self.box_gesture.is_armed() {
                let delta = response.drag_delta();
                if delta != egui::Vec2::ZERO {
                    self.camera.pan_by_screen_delta(delta, rect.size(), map_size);
                }
            }

            // カーソル中心ズーム (ホイール / ピンチ / Ctrl+ホイール)。
            if pointer_on_map {
                if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                    let (scroll, zoom_delta) =
                        ctx.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
                    let factor = (scroll * 0.0025).exp() * zoom_delta;
                    if (factor - 1.0).abs() > 1e-6 {
                        self.camera.zoom_at(factor, pos, rect, map_size);
                    }
                }
            }

            // ホバーピック。
            self.hovered = ProvinceId(0);
            let hover_pos = if pointer_on_map && !response.dragged() && has_map {
                ctx.input(|i| i.pointer.hover_pos())
            } else {
                None
            };
            if let Some(pos) = hover_pos {
                let uv = self.camera.screen_to_uv(pos, rect, map_size);
                self.hovered = self.world.pick_province_uv(uv[0], uv[1]);
            }

            // 画面内のユニットマーカー (クリック判定と描画で共用)。
            let markers = if has_map {
                let view = OverlayView {
                    camera: &self.camera,
                    rect,
                    map_size,
                };
                ui::units::build_unit_markers(&view, &self.world, self.selection.ids())
            } else {
                Vec::new()
            };

            // 戦場マーカー (剣のバッジのクリックでそのプロヴィンスを選択 = 戦闘パネル表示)。
            let battle_markers = if has_map {
                let view = OverlayView {
                    camera: &self.camera,
                    rect,
                    map_size,
                };
                ui::battles::build_battle_markers(&view, &self.world)
            } else {
                Vec::new()
            };

            // 範囲選択が確定したら、枠の中のマーカーのユニットを選ぶ。
            if let GestureOutcome::Box(selected_rect) = gesture {
                self.apply_box_selection(&ctx, selected_rect, &markers);
                if !self.selection.is_empty() {
                    self.project_nav.close();
                    self.diplomacy_nav.close();
                }
            }

            // 左クリック: 戦闘バッジ上ならその戦場を選択、マーカー上ならユニット選択 (プロヴィンス選択は変えない)。
            // それ以外はプロヴィンス選択 (海域クリックで解除) し、ユニット選択を解除する。
            // 「移動先を選ぶ」の最中は、左クリック / タップした場所 (記号・戦場のバッジ上ならその県) を移動先にする。
            // 範囲選択のあとの指離しはクリックにしない。待機完了のあと動かさずに離したときは、egui が (0.8 秒超で)
            // クリックと見なさなくても、通常のクリックとして扱う。
            let click_pos = match gesture {
                GestureOutcome::Box(_) => None,
                GestureOutcome::ReleasedInPlace(p) if !response.clicked() => Some(p),
                _ if response.clicked() => response.interact_pointer_pos(),
                _ => None,
            };
            if has_map && !modal {
                if let Some(pos) = click_pos {
                    if self.move_pick {
                        let to = if let Some(b) = ui::battles::hit_battle_badge(&battle_markers, pos) {
                            b.province
                        } else if let Some(m) = ui::units::hit_marker(&markers, pos) {
                            m.province
                        } else {
                            let uv = self.camera.screen_to_uv(pos, rect, map_size);
                            self.world.pick_province_uv(uv[0], uv[1])
                        };
                        self.finish_move_pick(to);
                    } else if self.map_mode == MapView::Diplomacy {
                        self.project_nav.close();
                        // 外交マップ: 国を押すと国家ビュー。県は選ばない。
                        if let Some(b) = ui::battles::hit_battle_badge(&battle_markers, pos) {
                            self.open_country_at(&ctx, b.province);
                        } else if let Some(m) = ui::units::hit_marker(&markers, pos) {
                            let (province, units) = (m.province, m.units.clone());
                            if self.has_own_unit(&units) {
                                // 自国の部隊は今と同じく選択。窓は閉じて、部隊パネル (移動先を選ぶなど) を見せる。
                                self.diplomacy_nav.close();
                                self.pick_diplomacy_center(province);
                                let additive = ctx.input(|i| i.modifiers.shift || i.modifiers.ctrl);
                                self.click_unit_marker(&units, additive);
                            } else {
                                self.open_country_at(&ctx, province);
                            }
                        } else {
                            let uv = self.camera.screen_to_uv(pos, rect, map_size);
                            let province = self.world.pick_province_uv(uv[0], uv[1]);
                            self.open_country_at(&ctx, province);
                        }
                    } else {
                        // ふつうの地図で県か部隊を押すと、外交と仕事の窓を閉じてそのパネルを出す。
                        self.diplomacy_nav.close();
                        self.project_nav.close();
                        if let Some(b) = ui::battles::hit_battle_badge(&battle_markers, pos) {
                            self.selected = b.province;
                            self.selection.clear();
                        } else if let Some(m) = ui::units::hit_marker(&markers, pos) {
                            let units = m.units.clone();
                            let additive = ctx.input(|i| i.modifiers.shift || i.modifiers.ctrl);
                            self.click_unit_marker(&units, additive);
                        } else {
                            let uv = self.camera.screen_to_uv(pos, rect, map_size);
                            self.selected = self.world.pick_province_uv(uv[0], uv[1]);
                            self.selection.clear();
                            // 同じ県を押し直しても、圧縮レイアウトでは県パネルを前に出す。
                            self.left_focus = ui::hud::LeftFocus::Province;
                        }
                    }
                }
            }
            if self.move_pick && pointer_on_map {
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            // 右クリック: ユニット選択中なら移動命令 (画面上のボタン「移動先を選ぶ」でも同じことができる)。
            if response.secondary_clicked() && has_map && !self.selection.is_empty() && !modal {
                if let Some(pos) = response.interact_pointer_pos() {
                    let uv = self.camera.screen_to_uv(pos, rect, map_size);
                    let to = self.world.pick_province_uv(uv[0], uv[1]);
                    self.order_selected_units_move(to);
                }
            }

            if self.gpu_ready && has_map {
                let mut uniforms = render::MapUniforms::new(
                    &self.camera,
                    rect.size(),
                    map_size,
                    self.hovered.0,
                    self.selected.0,
                    self.focused_realm_id(),
                    render::sea_color(self.world.scenario().display.as_ref()),
                );
                if self.map_mode == MapView::Diplomacy {
                    uniforms.flags |= render::FLAG_DIPLOMACY;
                }
                render::paint_map(ui.painter(), rect, uniforms);
            } else {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    ui::loc::t("map.not_loaded", "マップが読み込まれていません。assets ディレクトリを確認してください"),
                    egui::FontId::proportional(theme::TEXT_HEADING),
                    theme::TEXT_SECONDARY,
                );
            }

            // オーバーレイ線分: マップの上・ウィンドウ類の下。マップ矩形でクリップする。
            if has_map {
                self.paint_overlays(&ui.painter().with_clip_rect(rect), rect, map_size, &markers, &battle_markers);
            }

            self.paint_box_gesture(&ui.painter().with_clip_rect(rect));

            if let Some(pos) = hover_pos.filter(|_| !modal && self.capture.is_none()) {
                if let Some(b) = ui::battles::hit_battle_badge(&battle_markers, pos) {
                    hud::battle_hover_tooltip(&ctx, &self.world, b.battle, pos, self.ui_mode);
                } else if let Some(m) = ui::units::hit_marker(&markers, pos) {
                    let preview = self.attack_preview_at(m.province);
                    hud::unit_hover_tooltip(&ctx, &self.world, m, pos, self.ui_mode, preview);
                } else {
                    let preview = self.attack_preview_at(self.hovered);
                    hud::hover_tooltip(&ctx, &self.world, self.hovered, pos, self.ui_mode, preview);
                }
            }
        });
    }
}

impl GsgApp {
    /// 自国の部隊が 1 つでも含まれるか (観戦中は自国がない)。
    fn has_own_unit(&self, units: &[UnitId]) -> bool {
        self.player.is_some_and(|p| {
            units.iter().any(|&u| self.world.unit(u).is_some_and(|u| self.world.same_top_realm(p, u.owner)))
        })
    }

    /// 外交マップで県を押した: 所有国の国家ビューを開き、中心もその国にする。海と無所属の土地では窓を閉じる。
    fn open_country_at(&mut self, ctx: &egui::Context, province: ProvinceId) {
        self.selection.clear();
        let owner = self
            .world
            .province(province)
            .filter(|p| p.kind == ProvinceKind::Land)
            .map_or(RealmId(0), |p| self.world.top_realm(self.world.province_owner(p.id)));
        if owner.0 == 0 {
            self.selected = ProvinceId(0);
            self.diplomacy_nav.close();
            return;
        }
        self.diplomacy_pick = Some(owner);
        self.open_diplomacy(ctx, DipPage::Realm(owner));
        self.refresh_diplomacy_scene();
    }

    /// 外交マップで県をタップしたら、その県の所有国を中心にする (海と無所属では変えない)。
    fn pick_diplomacy_center(&mut self, province: ProvinceId) {
        if self.map_mode != MapView::Diplomacy || !self.world.province(province).is_some_and(|p| p.kind == ProvinceKind::Land) {
            return;
        }
        let owner = self.world.top_realm(self.world.province_owner(province));
        if owner.0 != 0 {
            self.diplomacy_pick = Some(owner);
            self.refresh_diplomacy_scene();
        }
    }

    /// マップシェーダーで二重輪郭 (C2) を描く最上位 `RealmId` (`0` = 強調なし)。
    /// 陣営選択中は選んでいる陣営、外交マップでは中心の国。
    pub(crate) fn focused_realm_id(&self) -> u16 {
        if self.phase == Phase::NationSelect {
            self.nation_choice.map_or(0, |r| self.world.top_realm(r).0)
        } else if self.map_mode == MapView::Diplomacy {
            self.diplomacy_scene.center().map_or(0, |r| r.0)
        } else {
            0
        }
    }

    /// 隣接線・経路のオーバーレイ描画。
    fn paint_overlays(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        map_size: (u32, u32),
        markers: &[UnitMarker],
        battle_markers: &[ui::battles::BattleMarker],
    ) {
        let view = OverlayView {
            camera: &self.camera,
            rect,
            map_size,
        };
        // 海峡の接続線はプレイヤーにも常に見せる (地図の上・ほかのオーバーレイとユニットの下)。
        hud::draw_strait_links(painter, &view, &self.world);
        // M5c: 国名ラベル (国家モードと外交マップ。海峡線の上・要所のマーカーやユニットの下の背景層。操作は受けない)。
        let diplomacy = self.map_mode == MapView::Diplomacy;
        if self.map_mode == MapMode::Country || diplomacy {
            let ui_time = (!self.tick_driver.paused
                && self.capture.is_none()
                && self.phase == Phase::Playing)
                .then(|| painter.ctx().input(|i| i.time));
            let mut labels = ui::country_labels::build_label_placements_throttled(&view, &self.world, ui_time);
            if diplomacy {
                for l in &mut labels {
                    l.land = self.diplomacy_scene.relation(self.world.top_realm(l.realm)).fill();
                }
            }
            ui::country_labels::draw_country_labels(painter, &labels);
        }
        // 隣接線は開発用の表示 (プレイヤーモードでは出さない)。
        if self.show_adjacency_overlay && self.ui_mode.is_developer() {
            hud::draw_adjacency_overlay(painter, &view, &self.world, self.selected);
        }
        if let Some(result) = self.active_path.as_ref().and_then(|a| a.result.as_ref()) {
            hud::draw_path_overlay(painter, &view, &self.world, result);
        }
        // M5a: 要所 (首都・大都市) のマーカー。ユニットのカウンターの下に重ねる。
        let atlas = ui::icons::atlas(painter.ctx());
        // 外交マップでは、線と国名を隠さないように出さない。
        if !diplomacy {
            ui::landmarks::draw_landmark_markers(painter, &atlas, &self.world, &ui::landmarks::build_landmark_markers(&view, &self.world));
        }
        // ユニット: 残り経路 → マーカーの順 (マーカーを経路の上に)。
        ui::units::draw_unit_paths(painter, &view, &self.world, self.selection.ids());
        // 戦闘: 攻撃矢印 → 戦場の輪 → ユニットマーカー → 剣のバッジ (輪はマーカーの背面、バッジは前面)。
        ui::battles::draw_battle_arrows(painter, &view, &self.world);
        ui::battles::draw_battle_rings(painter, battle_markers);
        ui::units::draw_unit_markers(painter, &self.world, markers);
        ui::battles::draw_battle_badges(painter, &ui::icons::atlas(painter.ctx()), battle_markers);
        // M7b: 外交マップの線と記号 (関係を読むためのモードなので、部隊の上に重ねる)。
        if diplomacy {
            let arcs = ui::diplomacy_map::build_arcs(&view, &self.diplomacy_scene);
            ui::diplomacy_map::draw_arcs(painter, &atlas, &arcs);
        }
        // M5c: 操作ガイドが説明している地図マーカー・HUD セルの枠 (最前面の地図要素の上)。
        self.paint_guide_focus(painter, &view, markers);
    }

    /// 1 フレーム分の UI・入力・時間進行 (GPU 同期以外)。テストからも直接呼ぶ。
    fn update_frame(&mut self, ui: &mut egui::Ui, now: Instant) {
        let ctx = ui.ctx().clone();

        // 表示言語とシナリオの文言の表 (`Arc` の複製だけ)。このフレームの文言はすべてこれで引く。
        ui::loc::set_active(self.lang, &self.loc_table);

        // 効果音のレート制限は UI の時間 (入力時刻) で数える。シミュレーションの時間・速度とは無関係。
        // このフレームで最初に鳴らし得る音 (下の `notify` など) より前に、時刻と 1 フレームの上限を更新する。
        self.audio.begin_frame(ctx.input(|i| i.time));
        if let Some(note) = self.audio.take_note() {
            self.console.push(LogKind::Info, note);
        }

        #[cfg(target_arch = "wasm32")]
        if let Some(warn) = crate::web::take_storage_warning() {
            self.console.push(LogKind::Error, warn.clone());
            self.notify(warn, true);
        }
        #[cfg(target_arch = "wasm32")]
        if let Some((msg, is_err)) = crate::web::take_share_feedback() {
            if let Some(card) = &mut self.share_card {
                card.status = Some((msg, is_err));
            } else {
                self.notify(msg, is_err);
            }
        }
        #[cfg(target_arch = "wasm32")]
        if let Some((msg, is_err)) = crate::web::take_display_feedback() {
            self.notify(msg, is_err);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.poll_share_screenshot();

        // 0. UI 倍率 (メニューで変えたときだけ反映)。終了要求が承認されていればウィンドウを閉じる。
        if self.applied_ui_scale != Some(self.ui_scale) {
            ctx.set_zoom_factor(self.ui_scale.factor());
            self.applied_ui_scale = Some(self.ui_scale);
        }
        #[cfg(target_arch = "wasm32")]
        theme::set_safe_insets(&ctx, crate::web::safe_insets(self.ui_scale.factor()));
        if self.quit_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        // 1. 表示モード切替 (F12) とコンソール開閉キー (TextEdit がキーを読む前に処理)。
        //    コンソールは開発者モードでのみ開く。
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F12)) {
            self.run_app_command(AppCommand::ToggleDevMode, false);
            self.close_console_unless_developer(&ctx);
        }
        if self.ui_mode.is_developer() {
            self.console.handle_toggle_keys(&ctx);
        }

        // M5c: 操作ガイドの言い方 (タッチを受けたらタッチ表記、マウスだけなら PC 表記)。
        self.guide.observe_input(&ctx);

        // 2. HUD 5 クラスタ・モーダル・コンソールを先に登録 (ヒットテスト優先・CentralPanel は全画面)。
        let outcome = self.console.show(&ctx, &mut self.world, self.selected);
        self.handle_submit_outcome(outcome);
        self.validate_selection();
        self.show_overlays(&ctx);

        // 4. ショートカット (コンソール非フォーカス時のみ)。
        self.handle_shortcuts(&ctx);

        // 5. 時間進行 (一時停止切替の反映後。国選択・終局画面の間は進めない)。
        let end_before = self.end_screen;
        if !self.modal_active() {
            self.step_clock(now);
        }
        self.check_match_end();
        if self.end_screen != end_before {
            ctx.request_repaint();
        }

        // 6. マップ (時間進行で解散・移動したユニットも反映)。
        self.validate_selection();
        self.map_panel(ui);

        // 7. 再生中のみ連続再描画。一時停止中は入力イベントが来るまでアイドル。
        if !self.tick_driver.paused {
            ctx.request_repaint();
        }
    }

    /// GPU の `max_texture_dimension_2d` を超える地図画像を 1 回だけコンソールとトーストで警告する。
    fn check_oversized_id_texture(&mut self) {
        if self.gpu_stats.id_tex_oversized == self.reported_oversized_tex {
            return;
        }
        self.reported_oversized_tex = self.gpu_stats.id_tex_oversized;
        if let Some(((w, h), max_dim)) = self.gpu_stats.id_tex_oversized {
            let msg = ui::loc::tf(
                "map.err.texture_too_large",
                "地図画像 ({w}×{h}) が GPU の最大テクスチャサイズ ({max}px) を超えているため表示できません",
                &[
                    ("w", &w.to_string()),
                    ("h", &h.to_string()),
                    ("max", &max_dim.to_string()),
                ],
            );
            self.console.push(LogKind::Error, msg.clone());
            self.notify(msg, true);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn poll_share_screenshot(&mut self) {
        let taken = self.share_card.as_mut().and_then(|c| {
            let (slot, rect, ppp) = c.pending_shot.as_ref()?;
            let img = slot.lock().ok().and_then(|mut g| g.take())?;
            Some((img, *rect, *ppp))
        });
        let Some((img, rect, ppp)) = taken else {
            return;
        };
        let result = (|| -> Result<PathBuf, String> {
            let png = share::crop_and_encode_png(&img, rect, ppp)?;
            std::fs::create_dir_all(&self.saves_dir).map_err(|e| ui::loc::tf("share.err.mkdir", "フォルダを作成できません: {e}", &[("e", &e.to_string())]))?;
            let path = self.saves_dir.join(format!("result_{}.png", self.world.clock().tick));
            std::fs::write(&path, png).map_err(|e| ui::loc::tf("share.err.write", "画像を書き込めません: {e}", &[("e", &e.to_string())]))?;
            Ok(path)
        })();
        if let Some(card) = &mut self.share_card {
            card.pending_shot = None;
            card.status = Some(match result {
                Ok(path) => (ui::loc::tf("share.status.saved", "結果画像を保存しました: {path}", &[("path", &path.display().to_string())]), false),
                Err(e) => (e, true),
            });
        }
    }
}

impl eframe::App for GsgApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // 画面キャプチャ (`--capture-dir`) の台本を 1 コマ進める。通常起動では None。
        if let Some(mut cap) = self.capture.take() {
            let done = cap.drive(self, ui.ctx());
            if done {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            self.capture = Some(cap);
        }
        self.update_frame(ui, Instant::now());

        // このフレームで発生した変更を GPU へ (dirty のときのみ)。
        // write_texture はこのフレームの egui 描画 submit より前に反映される。
        if let Some(rs) = frame.wgpu_render_state() {
            let layer = match self.map_mode {
                MapView::Core(mode) => render::MapLayer::Core(mode),
                MapView::Diplomacy => render::MapLayer::Diplomacy(&self.diplomacy_scene),
            };
            self.gpu_stats = render::sync_world(rs, &mut self.world, layer);
            self.check_oversized_id_texture();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let exe = std::env::current_exe().ok();
    let assets = find_assets_dir(parse_assets_arg(&args).as_deref(), &cwd, exe.as_deref());
    let initial_selected = parse_select_arg(&args);
    let ui_mode = if parse_dev_arg(&args) { UiMode::Developer } else { UiMode::Player };
    let capture_error = Arc::new(Mutex::new(None));
    let startup = Startup {
        player_tag: parse_flag_value(&args, "--player").map(str::to_owned),
        saves_dir: cwd.join("saves"),
        capture_dir: parse_flag_value(&args, "--capture-dir").map(PathBuf::from),
        capture_error: Arc::clone(&capture_error),
        lang_override: parse_lang_arg(&args),
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("GrandStrategyEngine")
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([640.0, 400.0]);
    if let Some(icon) = ui::gfx::app_icon_data() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    if startup.capture_dir.is_some() {
        // キャプチャ中は圧縮レイアウト (844×390) まで縮められるよう最小サイズを外す (内寸は台本が合わせる)。
        viewport = viewport.with_inner_size([1600.0, 900.0]).with_min_inner_size([320.0, 240.0]);
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        multisampling: 1,
        depth_buffer: 0,
        ..Default::default()
    };
    let run = eframe::run_native(
        "GrandStrategyEngine",
        options,
        Box::new(move |cc| {
            if startup.capture_dir.is_some() {
                cc.egui_ctx.set_pixels_per_point(1.0);
            }
            Ok(Box::new(GsgApp::new(cc, assets, initial_selected, ui_mode, startup)))
        }),
    );
    if let Err(e) = run {
        eprintln!("eframe error: {e}");
        return std::process::ExitCode::FAILURE;
    }
    if let Ok(g) = capture_error.lock() {
        if g.is_some() {
            return std::process::ExitCode::FAILURE;
        }
    }
    std::process::ExitCode::SUCCESS
}

/// Web 版の入口 (wasm-bindgen が読み込み直後に呼ぶ)。実体は [`web::start`]。
#[cfg(target_arch = "wasm32")]
fn main() {
    web::start();
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) struct TestTempDir(pub(crate) PathBuf);

    impl TestTempDir {
        pub(crate) fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl std::ops::Deref for TestTempDir {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for TestTempDir {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn parses_assets_and_select_flags() {
        let a = |v: &[&str]| parse_assets_arg(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["--assets", "x/y"]), Some(PathBuf::from("x/y")));
        assert_eq!(a(&["--foo", "--assets=z"]), Some(PathBuf::from("z")));
        assert_eq!(a(&["--assets"]), None);
        assert_eq!(a(&[]), None);

        let s = |v: &[&str]| parse_select_arg(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(s(&["--select", "42"]), Some(ProvinceId(42)));
        assert_eq!(s(&["--select=7"]), Some(ProvinceId(7)));
        assert_eq!(s(&["--select", "abc"]), None);
        assert_eq!(s(&[]), None);
    }

    #[test]
    fn parses_lang_flag() {
        let l = |v: &[&str]| parse_lang_arg(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(l(&["--lang", "en"]), Some(Lang::En));
        assert_eq!(l(&["--lang", "ja"]), Some(Lang::Ja));
        assert_eq!(l(&["--lang=en"]), Some(Lang::En));
        assert_eq!(l(&["--lang=ja"]), Some(Lang::Ja));
        assert_eq!(l(&["--dev", "--lang=EN-us", "--assets", "x"]), Some(Lang::En));
        assert_eq!(l(&["--lang", "fr"]), None, "対応していない言語は無視する");
        assert_eq!(l(&["--lang"]), None);
        assert_eq!(l(&[]), None);
        assert_eq!(Startup::default().lang_override, None);
    }

    #[test]
    fn finds_assets_dir_in_order() {
        let root = TestTempDir::new("gsg_app_assets_test");
        let nested = root.join("crates").join("gsg-app");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(root.join("assets").join("data")).unwrap();
        std::fs::write(root.join("assets").join("data").join("realms.json"), "[]").unwrap();

        // ../../assets からの発見
        let found = find_assets_dir(None, &nested, None).unwrap();
        assert!(looks_like_assets_dir(&found));
        // ./assets からの発見
        assert_eq!(find_assets_dir(None, &root, None).unwrap(), root.join("assets"));
        // prototype があれば prototype を優先し、明示 --assets では任意のフォルダを指定できる。
        std::fs::create_dir_all(root.join("assets").join("prototype").join("data")).unwrap();
        std::fs::write(root.join("assets").join("prototype").join("data").join("realms.json"), "[]").unwrap();
        assert_eq!(find_assets_dir(None, &root, None).unwrap(), root.join("assets").join("prototype"));
        assert_eq!(find_assets_dir(None, &nested, None).unwrap(), nested.join("..").join("..").join("assets").join("prototype"));
        // CLI 指定が最優先、無効なら明示エラー
        assert_eq!(
            find_assets_dir(Some(&root.join("assets")), &nested, None).unwrap(),
            root.join("assets")
        );
        assert!(find_assets_dir(Some(&root.join("nope")), &root, None).is_err());
        assert!(find_assets_dir(None, &root.join("crates"), None).is_err());
    }

    pub(crate) fn make_test_app() -> GsgApp {
        ui::loc::set_active(Lang::Ja, &Arc::default());
        let mut world = World::empty([18, 38, 64]);
        world.map_width = 4;
        world.map_height = 4;
        world.id_grid = vec![1; 16];
        world.provinces.push(gsg_core::Province {
            id: ProvinceId(1),
            name: "テスト県".into(),
            rgb: [200, 100, 50],
            kind: gsg_core::ProvinceKind::Land,
            state_id: None,
            controller: None,
        });
        GsgApp {
            world,
            assets_dir: None,
            gfx_generation: 0,
            camera: Camera2D::default(),
            console: Console::default(),
            hovered: ProvinceId(0),
            selected: ProvinceId(0),
            gpu_stats: GpuStats::default(),
            reported_oversized_tex: None,
            gpu_ready: false,
            tick_driver: TickDriver::default(),
            pathfinder: Pathfinder::new(),
            show_adjacency_overlay: false,
            active_path: None,
            map_mode: MapView::default(),
            diplomacy_pick: None,
            diplomacy_scene: Scene::default(),
            diplomacy_legend: None,
            selection: UnitSelection::default(),
            box_gesture: BoxGesture::default(),
            last_map_rect: egui::Rect::NOTHING,
            ui_mode: UiMode::default(),
            phase: Phase::Playing,
            player: None,
            nation_choice: None,
            notices: VecDeque::new(),
            log_open: false,
            army_panel_open: false,
            diplomacy_nav: DipNav::default(),
            project_nav: ProjectNav::default(),
            decisions_open: false,
            replay: None,
            replay_data_hash: 0,
            replay_previous: None,
            events_later: std::collections::BTreeSet::new(),
            menu_open: false,
            menu_saves: Vec::new(),
            confirm: None,
            end_screen: EndScreen::None,
            move_pick: false,
            player_units: BTreeSet::new(),
            saves_dir: std::env::temp_dir().join("gsg_test_saves_unused"),
            capture: None,
            ui_scale: UiScale::default(),
            // 既存のテストは日本語の文言を確かめるので、OS の言語に関わらず日本語で固定する。
            lang_pref: LangPref::Ja,
            lang: Lang::Ja,
            lang_override: None,
            loc_table: Arc::default(),
            web_titles: None,
            applied_ui_scale: Some(UiScale::default()),
            toast: None,
            toast_pending: None,
            left_focus: LeftFocus::default(),
            left_seen: (ProvinceId(0), Vec::new()),
            auto_pause: true,
            quit_requested: false,
            share_card: None,
            inspect: ui::inspect::Inspect::default(),
            event_modal_since: None,
            event_bell_muted: BTreeSet::new(),
            // 既存のテストの邪魔をしないよう既読で始める (ガイドのテストは明示的に未読へ戻す)。
            guide: ui::guide::GuideState { seen: true, ..Default::default() },
            // 鳴らした音を記録するだけの再生口 (テストは `app.audio.take_recorded_sfx()` で確かめる)。
            audio: audio::Audio::new(
                Box::new(audio::RecordingBackend::default()),
                audio::SfxBank::shared_default(),
                audio::AudioSettings::default(),
            ),
        }
    }

    /// 実アプリと同じ `update_frame` を 1 フレーム回す (GPU 同期のみ省略)。
    pub(crate) fn run_frame_at(ctx: &egui::Context, app: &mut GsgApp, events: Vec<egui::Event>, now: Instant) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, now));
        out.textures_delta.clear();
    }

    /// 画面サイズと入力時刻 (秒) を指定して 1 フレーム回す (レイアウト・トースト・長押しのテスト用)。
    pub(crate) fn run_frame_sized(
        ctx: &egui::Context,
        app: &mut GsgApp,
        size: egui::Vec2,
        events: Vec<egui::Event>,
        time: f64,
    ) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            time: Some(time),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, Instant::now()));
        out.textures_delta.clear();
    }

    pub(crate) fn run_frame(ctx: &egui::Context, app: &mut GsgApp, events: Vec<egui::Event>) {
        run_frame_at(ctx, app, events, Instant::now());
    }

    pub(crate) fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    pub(crate) fn text(t: &str) -> egui::Event {
        egui::Event::Text(t.into())
    }

    // ---- 時間駆動 ----

    #[test]
    fn tick_rates_increase_with_speed_and_clamp() {
        for unit in [TickUnit::Hour, TickUnit::Day] {
            let rates: Vec<f64> = (1..=5).map(|s| ticks_per_sec(unit, s)).collect();
            assert!(rates.windows(2).all(|w| w[0] < w[1]), "{unit:?}: {rates:?}");
            assert_eq!(ticks_per_sec(unit, 0), rates[0]);
            assert_eq!(ticks_per_sec(unit, 9), rates[4]);
        }
        assert_eq!(ticks_per_sec(TickUnit::Hour, 3), 24.0, "3速 = 1 秒/日");
    }

    #[test]
    fn tick_driver_accumulates_fractions_and_ignores_paused_time() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut d = TickDriver::default();
        // 一時停止中は常に 0。
        assert_eq!(d.accumulate(ms(0), true, 24.0), 0);
        // 再生開始フレームは基準記録のみ。
        assert_eq!(d.accumulate(ms(1000), false, 24.0), 0);
        // 100ms × 24/s = 2.4 → 2 ティック、端数 0.4 を保持。
        assert_eq!(d.accumulate(ms(1100), false, 24.0), 2);
        assert_eq!(d.accumulate(ms(1200), false, 24.0), 2); // 0.4 + 2.4 = 2.8
        assert_eq!(d.accumulate(ms(1300), false, 24.0), 3); // 0.8 + 2.4 = 3.2
        // 一時停止 → 長時間待機 → 再開しても待機時間は加算されない。
        assert_eq!(d.accumulate(ms(1400), true, 24.0), 0);
        assert_eq!(d.accumulate(ms(60_000), false, 24.0), 0);
        assert_eq!(d.accumulate(ms(60_100), false, 24.0), 2);
    }

    #[test]
    fn tick_driver_caps_ticks_per_frame_and_discards_excess() {
        let t0 = Instant::now();
        let mut d = TickDriver::default();
        d.accumulate(t0, false, 240.0);
        // dt は 0.25 秒にクランプ: 0.25 × 240 = 60 > 上限 → 上限のみ進めて残りは破棄。
        assert_eq!(d.accumulate(t0 + Duration::from_secs(5), false, 240.0), MAX_TICKS_PER_FRAME);
        assert_eq!(d.accumulator, 0.0);
        // 60fps 相当なら上限内 (16.7ms × 240 = 4 ティック)。
        let t1 = t0 + Duration::from_secs(5);
        assert_eq!(d.accumulate(t1 + Duration::from_micros(16_667), false, 240.0), 4);
        // 低速 (1速) でスパイクしても 0.25 秒分しか進まない。
        let mut slow = TickDriver::default();
        slow.accumulate(t0, false, 4.0);
        assert_eq!(slow.accumulate(t0 + Duration::from_secs(30), false, 4.0), 1);
    }

    #[test]
    fn running_clock_advances_world_ticks_via_frames() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        app.tick_driver.paused = false;
        let t0 = Instant::now();
        run_frame_at(&ctx, &mut app, vec![], t0);
        assert_eq!(app.world.clock().tick, 0, "再生開始フレームは進まない");
        run_frame_at(&ctx, &mut app, vec![], t0 + Duration::from_millis(250));
        // 3速 (24 ティック/秒) × 0.25 秒 = 6 ティック。
        assert_eq!(app.world.clock().tick, 6);
        // 一時停止中はフレームが回っても進まない。
        app.tick_driver.paused = true;
        run_frame_at(&ctx, &mut app, vec![], t0 + Duration::from_millis(500));
        assert_eq!(app.world.clock().tick, 6);
    }

    #[test]
    fn tick_driver_step_uses_own_speed_and_paused_state() {
        let t0 = Instant::now();
        let mut d = TickDriver::default();
        assert!(d.paused, "起動直後は一時停止");
        assert_eq!(d.speed, DEFAULT_SPEED);
        assert_eq!(d.step(t0, TickUnit::Hour), 0);
        d.paused = false;
        assert_eq!(d.step(t0, TickUnit::Hour), 0, "再生開始フレームは基準記録のみ");
        // 3 速 (24 ティック/秒) × 0.1 秒 = 2.4 → 2。
        assert_eq!(d.step(t0 + Duration::from_millis(100), TickUnit::Hour), 2);
        // 5 速 (240 ティック/秒) × 0.05 秒 = 12 (端数 0.4 を含めて 12.4 → 12)。
        d.speed = 5;
        assert_eq!(d.step(t0 + Duration::from_millis(150), TickUnit::Hour), 12);
        // 時間単位が Day なら 5 速は 30 ティック/秒。
        let mut day = TickDriver { paused: false, speed: 5, ..TickDriver::default() };
        day.step(t0, TickUnit::Day);
        assert_eq!(day.step(t0 + Duration::from_millis(100), TickUnit::Day), 3);
    }

    // ---- AppCommand / 2 段パース (コンソール経由) ----

    #[test]
    fn console_app_commands_change_app_state_not_world() {
        let mut app = japan_app();
        let before = format!("{:?}", app.world);
        // `rules.unit_speed` と部隊の種類の `speed` (シミュレーションの値) は app の再生速度とは別物。
        assert!(!before.contains("map_mode") && !before.contains("paused"));

        app.run_line("mapmode state");
        assert_eq!(app.map_mode, MapMode::State);
        app.run_line("map_mode province");
        assert_eq!(app.map_mode, MapMode::Province);
        app.run_line("speed 5");
        assert_eq!(app.tick_driver.speed, 5);
        app.run_line("pause");
        assert!(!app.tick_driver.paused);
        app.run_line("pause");
        assert!(app.tick_driver.paused);
        assert_eq!(
            format!("{:?}", app.world),
            before,
            "マップモード・速度・一時停止を変えても World は変化しない"
        );
        assert_eq!(app.map_mode, MapMode::Province);
        assert_eq!(app.top_bar_state().speed, 5);
        assert!(app.top_bar_state().paused);

        // 時間進行は World の tick だけを動かす。
        app.run_line("tick 48");
        assert_eq!(app.world.clock().tick, 48);
        assert!(app.console.last_log().unwrap().text.contains("1936-01-03 00:00"));
        app.run_line("tick 1000001");
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Error);
        assert_eq!(app.world.clock().tick, 48);
    }

    #[test]
    fn console_sim_commands_fall_through_to_core() {
        let mut app = japan_app();
        let kyu = app.world.realm_by_tag("KYU").unwrap();
        app.run_line("setowner 6 KYU");
        assert_eq!(app.world.state_owner(gsg_core::StateId(6)), kyu);
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Success);
        // 失敗 (未知のステート) は赤ログで World は無変更。
        let before = format!("{:?}", app.world);
        app.run_line("setowner 99 KYU");
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Error);
        assert_eq!(format!("{:?}", app.world), before);
        // help は app 側 + コア側のコマンドを結合して表示する (末尾はコア側の例)。
        let len = app.console.log_len();
        app.run_line("help");
        assert!(app.console.log_len() > len + 10);
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Help);
        assert!(app.console.last_log().unwrap().text.contains("path 1 47"));
    }

    #[test]
    fn console_units_query_lists_units_and_wars() {
        // コンソールは複数行の出力を 1 行ずつのログに分けて積む。
        let mut app = japan_app();
        let len = app.console.log_len();
        app.run_line("units");
        // 入力エコー + 見出し + 8 体。
        assert_eq!(app.console.log_len(), len + 10);
        let log = app.console.last_log().unwrap();
        assert_eq!(log.kind, LogKind::Info);
        assert!(log.text.contains("#8") && log.text.contains("KYU"), "{}", log.text);
        app.run_line("war EJP WJP");
        app.run_line("move 1 24");
        let len = app.console.log_len();
        app.run_line("units ejp");
        assert_eq!(app.console.log_len(), len + 6, "エコー + 見出し + 3 体 + 戦争行");
        assert_eq!(app.console.last_log().unwrap().text, "戦争中: EJP-WJP");
    }


    #[test]
    fn app_reload_carries_tick_and_keeps_app_state() {
        let mut app = japan_app();
        app.run_line("mapmode state");
        app.run_line("speed 4");
        app.run_line("tick 100");
        app.run_line("setcontroller 34 EJP");
        assert_eq!(app.world.provinces[34].controller, Some(app.world.realm_by_tag("EJP").unwrap()));
        app.selected = ProvinceId(34);

        app.run_line("reload");
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Success);
        assert_eq!(app.world.clock().tick, 100, "reload は tick を引き継ぐ");
        assert_eq!(app.map_mode, MapMode::State, "map_mode はアプリ側で保持");
        assert_eq!(app.tick_driver.speed, 4);
        let wjp = app.world.realm_by_tag("WJP").unwrap();
        assert_eq!(app.world.provinces[34].controller, Some(wjp), "占領はリロードで破棄");
        assert_eq!(app.selected, ProvinceId(34), "存在する選択 ID は維持");
    }

    #[test]
    fn app_reload_failure_keeps_world_and_logs_error() {
        // assets_dir が無い場合。
        let mut app = make_test_app();
        let before = format!("{:?}", app.world);
        app.run_line("reload");
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Error);
        assert_eq!(format!("{:?}", app.world), before);

        // データが壊れている場合は Staging でロールバックされる。
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let dir = TestTempDir::new("gsg_app_reload_test");
        for sub in ["data", "map"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
            for e in std::fs::read_dir(src.join(sub)).unwrap() {
                let e = e.unwrap();
                std::fs::copy(e.path(), dir.join(sub).join(e.file_name())).unwrap();
            }
        }
        let mut app = make_test_app();
        app.world = gsg_core::load_from_dir(&dir).unwrap();
        app.assets_dir = Some(dir.to_path_buf());
        app.run_line("tick 5");
        std::fs::write(dir.join("data/states.json"), "[]garbage").unwrap();
        let before = format!("{:?}", app.world);
        app.run_line("reload");
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Error);
        assert_eq!(format!("{:?}", app.world), before, "失敗時は World 無変更");
        assert_eq!(app.world.clock().tick, 5);
    }

    #[test]
    fn hud_and_shortcut_map_mode_do_not_touch_world() {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        let before = format!("{:?}", app.world);
        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![key(egui::Key::Num2)]);
        assert_eq!(app.map_mode, MapMode::State);
        run_frame(&ctx, &mut app, vec![key(egui::Key::Num3)]);
        assert_eq!(app.map_mode, MapMode::Province);
        run_frame(&ctx, &mut app, vec![key(egui::Key::Num1)]);
        assert_eq!(app.map_mode, MapMode::Country);
        assert_eq!(format!("{:?}", app.world), before);
    }

    // ---- Realm ツリー (HUD / コンソール) ----

    #[test]
    fn assets_dir_detection_accepts_legacy_countries_json() {
        let root = TestTempDir::new("gsg_app_legacy_assets");
        std::fs::create_dir_all(root.join("data")).unwrap();
        assert!(!looks_like_assets_dir(&root));
        std::fs::write(root.join("data").join("countries.json"), "[]").unwrap();
        assert!(looks_like_assets_dir(&root), "旧名 countries.json でも assets と判定する");
    }

    #[test]
    fn setparent_command_shows_suzerain_in_info_and_rejects_cycles() {
        let mut app = japan_app();
        app.run_line("setparent KYU WJP");
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Success);
        let (wjp, kyu) = (app.world.realm_by_tag("WJP").unwrap(), app.world.realm_by_tag("KYU").unwrap());
        assert_eq!(app.world.top_realm(kyu), wjp);

        // `info`: 直接の所有国と宗主国 (最上位) を併記。占領斜線と同じ判定で「占領中」を出す。
        app.run_line("info 43");
        let lines = ui::province_info_lines(&app.world, ProvinceId(43)).unwrap();
        assert!(lines.iter().any(|l| l.contains("所有国") && l.contains("KYU")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("宗主国") && l.contains("WJP")), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("[占領中]")));
        // 独立した国の県には宗主国行が出ない (同じなら 1 つだけ表示)。
        let lines = ui::province_info_lines(&app.world, ProvinceId(13)).unwrap();
        assert!(!lines.iter().any(|l| l.contains("宗主国")), "{lines:?}");

        // 宗主 WJP の駐留は占領扱いにならない。EJP の駐留は占領中。
        app.run_line("setcontroller 43 WJP");
        let p = app.world.province(ProvinceId(43)).unwrap();
        assert!(!ui::is_occupied(&app.world, p));
        app.run_line("setcontroller 43 EJP");
        let p = app.world.province(ProvinceId(43)).unwrap();
        assert!(ui::is_occupied(&app.world, p));
        let lines = ui::province_info_lines(&app.world, ProvinceId(43)).unwrap();
        assert!(lines.iter().any(|l| l.contains("[占領中]")), "{lines:?}");

        // 循環・自己参照はエラーログで World は無変更。
        let before = format!("{:?}", app.world);
        for line in ["setparent WJP KYU", "setparent KYU KYU", "setparent ZZZ WJP"] {
            app.run_line(line);
            assert_eq!(app.console.last_log().unwrap().kind, LogKind::Error, "{line}");
        }
        assert_eq!(format!("{:?}", app.world), before);
        app.run_line("setparent KYU none");
        assert_eq!(app.world.top_realm(kyu), kyu);
    }

    #[test]
    fn same_owner_path_ignores_suzerainty_and_hud_renders_for_puppet_province() {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        app.run_line("setparent KYU WJP");
        // 福岡 (40, KYU) から本州の大阪 (27, WJP) への same_owner 経路は、直接の controller が違うので
        // 宗主・傀儡の関係があっても通れない (M2 の確定仕様)。
        app.run_line("path 40 27 same_owner");
        assert!(path_of(&app).is_none(), "same_owner は直接の controller 一致のまま");
        app.run_line("path 40 27");
        assert!(path_of(&app).is_some());

        // 傀儡国領を選択した状態で HUD (選択パネル・ホバー) を描画しても落ちない。
        app.selected = ProvinceId(43);
        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![]);
        assert!(ctx.memory(|m| m.area_rect(hud::province_panel_id())).is_some());
    }

    // ---- ショートカット ----

    #[test]
    fn shortcuts_space_plus_minus_work_when_console_unfocused() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        run_frame(&ctx, &mut app, vec![]);
        assert!(app.tick_driver.paused);
        assert_eq!(app.tick_driver.speed, 3);

        run_frame(&ctx, &mut app, vec![key(egui::Key::Space)]);
        assert!(!app.tick_driver.paused, "Space で再生");
        run_frame(&ctx, &mut app, vec![key(egui::Key::Space)]);
        assert!(app.tick_driver.paused, "Space で一時停止");

        // テンキー / US: Key::Plus + Text("+") が同時に来ても 1 段階だけ。
        run_frame(&ctx, &mut app, vec![key(egui::Key::Plus), text("+")]);
        assert_eq!(app.tick_driver.speed, 4);
        // JIS (Shift + ;): Text("+") のみ。
        run_frame(&ctx, &mut app, vec![text("+")]);
        assert_eq!(app.tick_driver.speed, 5);
        // 上限でクランプ (エラーログも出さない)。
        let log_len = app.console.log_len();
        run_frame(&ctx, &mut app, vec![key(egui::Key::Equals)]);
        assert_eq!(app.tick_driver.speed, 5);
        assert_eq!(app.console.log_len(), log_len);

        for expected in [4, 3, 2, 1, 1] {
            run_frame(&ctx, &mut app, vec![key(egui::Key::Minus), text("-")]);
            assert_eq!(app.tick_driver.speed, expected);
        }
    }

    #[test]
    fn shortcuts_are_ignored_while_console_input_is_focused() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        app.console.set_open(&ctx, true);
        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![]);
        assert!(ctx.memory(|m| m.has_focus(Console::input_id())), "コンソール入力欄にフォーカス");

        run_frame(&ctx, &mut app, vec![key(egui::Key::Space), text(" ")]);
        run_frame(&ctx, &mut app, vec![key(egui::Key::Plus), text("+")]);
        run_frame(&ctx, &mut app, vec![key(egui::Key::Minus), text("-")]);
        assert!(app.tick_driver.paused, "入力中の Space で一時停止解除してはいけない");
        assert_eq!(app.tick_driver.speed, 3, "入力中の +/- で速度を変えてはいけない");
        assert_eq!(app.console.input, " +-", "文字はコンソールへ入力される");

        // コンソールを閉じれば再び効く。
        app.console.set_open(&ctx, false);
        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![key(egui::Key::Space)]);
        assert!(!app.tick_driver.paused);
    }

    // ---- HUD ----

    #[test]
    fn province_and_army_panels_anchor_left_without_overlapping() {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        app.selected = ProvinceId(24);
        app.selection.set_single(UnitId(1));
        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![]);
        let prov = ctx
            .memory(|m| m.area_rect(hud::province_panel_id()))
            .expect("プロヴィンスビューが表示されること");
        let army = ctx
            .memory(|m| m.area_rect(hud::army_panel_id()))
            .expect("部隊ビューが表示されること");
        assert!(prov.left().abs() < 1.0, "左端: {prov:?}");
        assert!((prov.bottom() - 800.0).abs() < 1.0, "左下端に接すること: {prov:?}");
        assert!((prov.width() - theme::LEFT_PANEL_W).abs() <= 4.0, "{prov:?}");
        assert!(army.left().abs() < 1.0, "左端: {army:?}");
        assert!((army.top() - theme::LEFT_TOP).abs() <= 1.0, "軍パネルは y = 76: {army:?}");
        assert!(army.bottom() < prov.top(), "部隊ビューとプロヴィンスビューが重ならないこと: army={army:?}, prov={prov:?}");
    }

    // ---- 経路 / 隣接 ----

    pub(crate) fn japan_app() -> GsgApp {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut app = make_test_app();
        app.world = gsg_core::load_from_dir(&dir).expect("assets を読み込めること");
        app.assets_dir = Some(dir);
        // 実データ (東日本連邦 = プレイヤー) のテスト用に、操作する陣営を設定する。
        app.player = app.find_top_realm("EJP");
        app
    }

    fn path_of(app: &GsgApp) -> Option<&PathResult> {
        app.active_path.as_ref().and_then(|a| a.result.as_ref())
    }

    #[test]
    fn path_command_finds_hokkaido_to_okinawa_and_clear_removes_it() {
        let mut app = japan_app();
        app.run_line("path 1 47");
        let r = path_of(&app).expect("海峡経由で北海道→沖縄へ到達");
        assert_eq!(
            r.provinces.iter().map(|p| p.0).collect::<Vec<_>>(),
            vec![1, 2, 5, 6, 15, 16, 17, 18, 26, 28, 33, 34, 35, 40, 43, 46, 47]
        );
        assert_eq!(r.total_cost, 12371);
        let last = app.console.last_log().unwrap();
        assert!(last.text.contains("µs") && last.text.contains("総コスト"), "{last:?}");

        app.run_line("path clear");
        assert!(app.active_path.is_none());
    }

    #[test]
    fn active_path_is_recomputed_after_territory_changes() {
        let mut app = japan_app();
        // 鹿児島(46) を別の国に占領させると、same_owner 経路はその県を通れない。
        app.run_line("path 40 47 same_owner");
        let before = path_of(&app).cloned();
        let kyu = app.world.province(ProvinceId(47)).unwrap().controller.unwrap();
        let other = app
            .world
            .realms
            .iter()
            .map(|c| c.id)
            .find(|&c| c.0 != 0 && c != kyu)
            .unwrap();
        let other_tag = app.world.realm(other).unwrap().tag.clone();
        let kyu_tag = app.world.realm(kyu).unwrap().tag.clone();
        assert!(before.is_some(), "九州→沖縄は同一支配国で到達可能");

        app.run_line(&format!("setcontroller 46 {other_tag}"));
        assert!(app.active_path.is_some(), "要求自体は保持");
        assert!(path_of(&app).is_none(), "鹿児島占領で沖縄への同一支配国ルートは断たれる");

        app.run_line(&format!("setcontroller 46 {kyu_tag}"));
        assert_eq!(path_of(&app).cloned(), before, "支配回復で経路が復活");
    }

    #[test]
    fn adj_command_lists_neighbors_with_kind_and_cost() {
        let mut app = japan_app();
        app.run_line("adj 1");
        let last = app.console.last_log().unwrap();
        assert!(last.text.contains("海峡") && last.text.contains("コスト"), "{last:?}");
        // 選択中プロヴィンスへのフォールバック。
        app.selected = ProvinceId(47);
        app.run_line("adj");
        assert!(app.console.last_log().unwrap().text.contains("→"));
        app.selected = ProvinceId(0);
        app.run_line("adj");
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Error);
    }

    #[test]
    fn overlays_draw_segments_for_adjacency_and_path() {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        app.run_line("path 1 47");
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 30.0), egui::vec2(1280.0, 770.0));
        let map_size = app.map_size();
        let mut counts = (0, 0);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().with_clip_rect(rect);
            let view = OverlayView {
                camera: &app.camera,
                rect,
                map_size,
            };
            counts.0 = hud::draw_adjacency_overlay(&painter, &view, &app.world, ProvinceId(1));
            counts.1 = hud::draw_path_overlay(&painter, &view, &app.world, path_of(&app).unwrap());
        });
        out.textures_delta.clear();
        assert!(counts.0 >= 1, "北海道の隣接線 (青函海峡) が描かれる");
        assert_eq!(counts.1, path_of(&app).unwrap().provinces.len() - 1);
        // 未選択なら何も描かない。
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let view = OverlayView {
                camera: &app.camera,
                rect,
                map_size,
            };
            assert_eq!(hud::draw_adjacency_overlay(ui.painter(), &view, &app.world, ProvinceId(0)), 0);
        });
        out.textures_delta.clear();
    }

    /// 海峡の接続線は、海峡のあるマップでは点を描き、海峡の無いマップでは何も描かない。
    #[test]
    fn strait_links_draw_dots_only_where_straits_exist() {
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 30.0), egui::vec2(1280.0, 770.0));
        let dots = |app: &GsgApp| {
            let mut n = 0;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let view = OverlayView { camera: &app.camera, rect, map_size: app.map_size() };
                n = hud::draw_strait_links(&ui.painter().with_clip_rect(rect), &view, &app.world);
            });
            out.textures_delta.clear();
            n
        };
        let japan = japan_app();
        let straits = japan.world.adjacency().edges.iter().filter(|e| e.kind == gsg_core::EdgeKind::Strait).count() / 2;
        assert!(straits >= 6);
        assert!(dots(&japan) >= straits, "海峡 1 本につき 1 つ以上の点");
        assert_eq!(dots(&make_test_app()), 0);
    }

    #[test]
    fn mouse_wheel_zooms_map_and_hovers_province() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        let map_pos = egui::pos2(640.0, 400.0);

        // 1フレーム目でパネル領域とヒットテスト用レイヤー順を確立し、2フレーム目でホバー確認。
        run_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(map_pos)]);
        run_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(map_pos)]);
        assert_eq!(app.hovered, ProvinceId(1), "マップ上でホバーピックできること");

        // マップ上でホイール上回転 → ズーム拡大。
        let before = app.camera.zoom;
        run_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(map_pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 120.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                    source: egui::MouseWheelSource::Wheel,
                },
            ],
        );
        assert!(
            app.camera.zoom > before,
            "マップ上のマウスホイールでズーム拡大されるべき (before={before}, after={})",
            app.camera.zoom
        );

        // マップ上でホイール下回転 → ズーム縮小。
        let zoomed_in = app.camera.zoom;
        run_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(map_pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -240.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                    source: egui::MouseWheelSource::Wheel,
                },
            ],
        );
        assert!(
            app.camera.zoom < zoomed_in,
            "マップ上のマウスホイール下でズーム縮小されるべき (before={zoomed_in}, after={})",
            app.camera.zoom
        );
    }

    #[test]
    fn mouse_wheel_over_console_does_not_zoom_map() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        app.console.set_open(&ctx, true);

        // 1フレーム目でコンソールウィンドウ(左下 12..692, 460..760)の配置を確定。
        let over_console = egui::pos2(200.0, 600.0);
        run_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(over_console)]);
        run_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(over_console)]);

        let before = app.camera.zoom;
        run_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(over_console),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 120.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                    source: egui::MouseWheelSource::Wheel,
                },
            ],
        );
        assert_eq!(
            app.camera.zoom, before,
            "コンソール上のホイール操作で背後マップがズームしてはいけない"
        );
        assert_eq!(
            app.hovered,
            ProvinceId(0),
            "コンソール上では背後マップがホバーされてはいけない"
        );
    }

    #[test]
    fn sea_province_selection_shows_kind_without_owner_and_blocks_land_path() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        app.world.provinces[1].state_id = Some(gsg_core::StateId(1));
        app.world.provinces[1].controller = Some(gsg_core::RealmId(1));
        app.world.provinces.push(gsg_core::Province {
            id: ProvinceId(2),
            name: "日本海".into(),
            rgb: [10, 20, 30],
            kind: gsg_core::ProvinceKind::Sea,
            state_id: None,
            controller: None,
        });
        app.world.provinces.push(gsg_core::Province {
            id: ProvinceId(3),
            name: "離れ島".into(),
            rgb: [40, 50, 60],
            kind: gsg_core::ProvinceKind::Land,
            state_id: Some(gsg_core::StateId(1)),
            controller: Some(gsg_core::RealmId(1)),
        });
        app.world.adjacency = gsg_core::AdjacencyGraph::build(
            4,
            3,
            1,
            false,
            false,
            &[1, 2, 3],
            &[],
        )
        .unwrap();

        // P1 - P2(Sea) - P3 の隣接があるが、陸の経路探索は海を通らない。
        assert!(!app.world.adjacency().neighbors(ProvinceId(1)).is_empty());
        let (res, _) = compute_path(&mut app.pathfinder, &app.world, ProvinceId(1), ProvinceId(3), false);
        assert!(res.is_none());

        // 海プロヴィンスを選択しても HUD が描画でき、info に所有者行が出ない。
        app.selected = ProvinceId(2);
        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![]);
        assert!(ctx.memory(|m| m.area_rect(hud::province_panel_id())).is_some());

        let lines = ui::province_info_lines(&app.world, ProvinceId(2)).unwrap();
        assert!(lines.iter().any(|l| l.contains("海域")), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("所有国")), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("ステート")), "{lines:?}");
    }

    // ---- ユニット (M3b Step 3) ----

    fn uv_of(app: &GsgApp, id: u16) -> [f32; 2] {
        crate::ui::anchors::anchor_uv(&app.world, ProvinceId(id)).expect("県の ID が範囲内")
    }

    pub(crate) fn screen_of(app: &GsgApp, id: u16) -> egui::Pos2 {
        app.camera.uv_to_screen(uv_of(app, id), app.last_map_rect, app.map_size())
    }

    /// 押下とリリースを別フレームで送る (egui のクリック判定)。
    pub(crate) fn click_at(ctx: &egui::Context, app: &mut GsgApp, pos: egui::Pos2, button: egui::PointerButton) {
        let ev = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run_frame(ctx, app, vec![egui::Event::PointerMoved(pos), ev(true)]);
        run_frame(ctx, app, vec![ev(false)]);
    }

    #[test]
    fn unit_markers_group_by_province_cull_offscreen_and_scale_with_zoom() {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        app.run_line("spawn EJP 23");
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 30.0), egui::vec2(1280.0, 770.0));
        let map_size = app.map_size();
        let view_markers = |app: &GsgApp| {
            let view = OverlayView {
                camera: &app.camera,
                rect,
                map_size,
            };
            (
                ui::units::build_unit_markers(&view, &app.world, app.selection.ids()),
                ui::units::marker_radius(&view),
            )
        };

        // 全体表示: 初期 8 体 + 追加 1 体が 8 プロヴィンスにまとまる (23 は 2 体)。
        let (all, r1) = view_markers(&app);
        assert_eq!(all.len(), 8);
        let m23 = all.iter().find(|m| m.province == ProvinceId(23)).unwrap();
        assert_eq!(m23.units, vec![UnitId(1), UnitId(9)]);
        assert_eq!(m23.owner, app.world.realm_by_tag("EJP").unwrap());

        // 描画しても落ちず、描いた数を返す。経路は移動中ユニットのみ。
        app.run_line("move 2 12");
        let mut drawn = (0, 0);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().with_clip_rect(rect);
            let view = OverlayView {
                camera: &app.camera,
                rect,
                map_size,
            };
            drawn.0 = ui::units::draw_unit_markers(&painter, &app.world, &all);
            drawn.1 = ui::units::draw_unit_paths(&painter, &view, &app.world, &[]);
        });
        out.textures_delta.clear();
        assert_eq!(drawn.0, 8);
        assert!(drawn.1 >= 1, "move 2 12 の残り経路");

        // 拡大すると半径が大きくなり、画面外のマーカーは作られない。
        app.camera.zoom_at(16.0, app.camera.uv_to_screen(uv_of(&app, 40), rect, map_size), rect, map_size);
        let (near, r16) = view_markers(&app);
        assert!(r16 > r1, "ズームで大きくなる: {r1} -> {r16}");
        assert!(!near.is_empty() && near.len() < 8, "福岡付近のみ: {near:?}");
        assert!(near.iter().all(|m| rect.expand(m.radius + 2.0).contains(m.pos)));

        // wrap_x の地図では左右の周期コピーにも描く (横長のビューポートで全体表示)。
        let wide = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(4000.0, 600.0));
        let mut cam = Camera2D::default();
        let count = |cam: &Camera2D| {
            let view = OverlayView {
                camera: cam,
                rect: wide,
                map_size,
            };
            ui::units::build_unit_markers(&view, &app.world, &[]).len()
        };
        let plain = count(&cam);
        cam.set_wrap(true, false);
        assert!(count(&cam) > plain, "折り返し位置にも描く");
    }

    #[test]
    fn click_selects_and_cycles_units_right_click_moves_and_esc_clears() {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        app.run_line("spawn EJP 23");
        app.selected = ProvinceId(13);
        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![]);

        // マーカーの左クリックでその場の自陣営ユニット全員を選択。同じマーカーを押し直しても全員選択を維持し、
        // 軍パネル行のタップ (`NarrowTo`) で 1 部隊へ絞れる。
        let p23 = screen_of(&app, 23);
        click_at(&ctx, &mut app, p23, egui::PointerButton::Primary);
        assert_eq!(app.selection.ids(), [UnitId(1), UnitId(9)]);
        click_at(&ctx, &mut app, p23, egui::PointerButton::Primary);
        assert_eq!(app.selection.ids(), [UnitId(1), UnitId(9)]);
        app.apply_inspector_actions(vec![crate::ui::hud::InspectorAction::NarrowTo(UnitId(1))]);
        assert_eq!(app.selection.ids(), [UnitId(1)]);
        assert_eq!(app.selected, ProvinceId(13), "マーカークリックはプロヴィンス選択を変えない");
        assert!(ctx.memory(|m| m.area_rect(hud::army_panel_id())).is_some());
        assert!(ctx.memory(|m| m.area_rect(hud::province_panel_id())).is_some());

        // 中立国 (戦争前の WJP) の領土へは交戦していないため進入不可 → HUD に理由を表示、World は無変更。
        let p24 = screen_of(&app, 24);
        let before = format!("{:?}", app.world);
        click_at(&ctx, &mut app, p24, egui::PointerButton::Secondary);
        assert_eq!(format!("{:?}", app.world), before);
        let toast = app.last_notice().cloned().expect("エラー通知");
        assert!(toast.error && toast.text.contains("交戦していないため"), "{toast:?}");
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Error);

        // 宣戦後は右クリックで MoveUnit が送られる。
        app.run_line("war EJP WJP");
        click_at(&ctx, &mut app, p24, egui::PointerButton::Secondary);
        let toast = app.last_notice().cloned().unwrap();
        assert!(!toast.error, "{toast:?}");
        let mv = app.world.unit(UnitId(1)).unwrap().movement.clone().expect("移動中");
        assert_eq!(mv.path.last(), Some(&ProvinceId(24)));
        let eta = app.world.unit_eta_ticks(UnitId(1)).unwrap();
        assert!(eta > 0);

        // 到着すると占領 (斜線) が付き、講和で戻る。
        app.run_line(&format!("tick {eta}"));
        let ejp = app.world.realm_by_tag("EJP").unwrap();
        assert_eq!(app.world.unit(UnitId(1)).unwrap().location, ProvinceId(24));
        assert_eq!(app.world.provinces[24].controller, Some(ejp));
        assert!(ui::is_occupied(&app.world, &app.world.provinces[24]));
        app.run_line("peace EJP WJP");
        assert!(!ui::is_occupied(&app.world, &app.world.provinces[24]));

        // Esc: まずユニット選択だけを解除し、次にプロヴィンス選択を解除する。
        run_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
        assert_eq!(app.selection.primary(), None);
        assert_eq!(app.selected, ProvinceId(13));
        run_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
        assert_eq!(app.selected, ProvinceId(0));

        // マーカー以外の左クリックはプロヴィンス選択 + ユニット選択解除 (24 には到着したユニット 1 がいる)。
        app.selection.set_single(UnitId(9));
        assert_eq!(app.world.units_at(ProvinceId(26)).count(), 0);
        let p26 = screen_of(&app, 26);
        click_at(&ctx, &mut app, p26, egui::PointerButton::Primary);
        assert_eq!(app.selected, ProvinceId(26));
        assert_eq!(app.selection.primary(), None);

        // 解散したユニットの選択は自動で外れる。
        app.selection.set_single(UnitId(9));
        app.run_line("disband 9");
        run_frame(&ctx, &mut app, vec![]);
        assert_eq!(app.selection.primary(), None);
    }

    #[test]
    fn blocked_move_during_ticks_is_reported_to_console_and_hud() {
        // 愛知 (23) → 高知 (39) は WJP 領の大阪 (27) を通る経路。宣戦中に命令してから講和すると、
        // WJP 領の手前で `UnitMoveBlocked { reason: CannotEnter }` になる
        // (M3c 以降、敵ユニットのいるプロヴィンスへの進入は停止ではなく戦闘になる)。
        let mut app = japan_app();
        app.run_line("war EJP WJP");
        app.selection.set_single(UnitId(1));
        app.order_selected_units_move(ProvinceId(39));
        let path = app.world.unit(UnitId(1)).unwrap().movement.clone().unwrap().path;
        assert!(path.contains(&ProvinceId(27)), "{path:?}");
        app.run_line("peace EJP WJP");
        app.notices.clear();
        app.run_line("tick 400");
        assert!(app.world.unit(UnitId(1)).unwrap().movement.is_none());
        let toast = app.last_notice().cloned().expect("選択中ユニットの停止は HUD に出る");
        assert!(toast.error && toast.text.contains("進入できません"), "{toast:?}");
    }

    #[test]
    fn battle_is_drawn_selectable_and_reported_to_hud() {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        // 愛知 (23) の EJP ユニット 1 が、WJP ユニットのいる大阪 (27) へ攻め込む。
        app.run_line("war EJP WJP");
        app.selection.set_single(UnitId(1));
        app.order_selected_units_move(ProvinceId(27));
        app.notices.clear();
        let mut started = false;
        for _ in 0..200 {
            app.run_line("tick 1");
            if !app.world.battles().is_empty() {
                started = true;
                break;
            }
        }
        assert!(started, "戦闘が始まること");
        // 開始通知 (選択中ユニットかどうかによらず常に出る)。
        let toast = app.last_notice().cloned().expect("戦闘開始は HUD に出る");
        assert!(toast.text.contains("開始") && toast.text.contains("大阪"), "{toast:?}");

        // 戦闘マーカー・矢印・兵力バーを描いても落ちず、戦場ごとに 1 つ作られる。
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 30.0), egui::vec2(1280.0, 770.0));
        let map_size = app.map_size();
        let view = OverlayView { camera: &app.camera, rect, map_size };
        let battle_markers = ui::battles::build_battle_markers(&view, &app.world);
        assert_eq!(battle_markers.len(), 1);
        assert_eq!(battle_markers[0].province, ProvinceId(27));
        let markers = ui::units::build_unit_markers(&view, &app.world, app.selection.ids());
        let mut arrows = 0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().with_clip_rect(rect);
            arrows = ui::battles::draw_battle_arrows(&painter, &view, &app.world);
            ui::battles::draw_battle_rings(&painter, &battle_markers);
            ui::units::draw_unit_markers(&painter, &app.world, &markers);
            ui::battles::draw_battle_badges(&painter, &ui::icons::atlas(&ctx), &battle_markers);
        });
        out.textures_delta.clear();
        assert_eq!(arrows, 1, "攻撃側 (愛知) から大阪への矢印 1 本");

        // 兵力バー: 戦闘が進むと平均兵力の割合が下がる。
        let ratio_of = |app: &GsgApp, id: u16| {
            let view = OverlayView { camera: &app.camera, rect, map_size };
            ui::units::build_unit_markers(&view, &app.world, &[])
                .into_iter()
                .find(|m| m.province == ProvinceId(id))
                .map(|m| m.strength_ratio)
        };
        let before = ratio_of(&app, 27).unwrap();
        app.run_line("tick 3");
        if app.world.battle_at(ProvinceId(27)).is_some() {
            assert!(ratio_of(&app, 27).unwrap() < before, "防御側の兵力バーが減る");
        }

        // 戦場バッジのクリックで戦闘パネルを選択し、落ちずに描画できる。
        if let Some(b) = app.world.battles().first().cloned() {
            assert!(app.world.attacking_battle(b.attackers[0]).is_some());
            run_frame(&ctx, &mut app, vec![]);
            let view = OverlayView { camera: &app.camera, rect: app.last_map_rect, map_size };
            let bm = ui::battles::build_battle_markers(&view, &app.world);
            let badge = bm[0].badge_center();
            click_at(&ctx, &mut app, badge, egui::PointerButton::Primary);
            assert_eq!(app.selected, ProvinceId(27));
            assert_eq!(app.selection.primary(), None);
            let battle_ui = frame_text(&ctx, &mut app, vec![]); // 戦闘パネルの描画
            assert!(!battle_ui.is_empty());
        }

        // 決着まで進める: 決着の通知が出る。
        app.notices.clear();
        let mut ended = false;
        for _ in 0..2000 {
            app.run_line("tick 1");
            if app.world.battles().is_empty() {
                ended = true;
                break;
            }
        }
        assert!(ended, "戦闘が決着すること");
        let toast = app.last_notice().cloned().expect("決着は HUD に出る");
        assert!(toast.text.contains("決着"), "{toast:?}");
    }

    // ---- 表示モード (M4a Step 2) ----

    /// 1 フレーム回し、描かれたすべてのテキストを改行区切りで返す。
    pub(crate) fn frame_text(ctx: &egui::Context, app: &mut GsgApp, events: Vec<egui::Event>) -> String {
        fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, Instant::now()));
        out.textures_delta.clear();
        let mut texts = Vec::new();
        out.shapes.iter().for_each(|cs| collect(&cs.shape, &mut texts));
        texts.join("\n")
    }

    /// 選択パネル・ホバーツールチップが出る状態にして、3 フレーム目のテキストを返す。
    pub(crate) fn panel_text(mode: UiMode) -> (GsgApp, String) {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        app.ui_mode = mode;
        app.run_line("spawn EJP 23");
        app.selected = ProvinceId(13);
        app.selection.set_single(UnitId(1));
        run_frame(&ctx, &mut app, vec![]);
        let hover = screen_of(&app, 27);
        let moved = || vec![egui::Event::PointerMoved(hover)];
        run_frame(&ctx, &mut app, moved());
        let text = frame_text(&ctx, &mut app, moved());
        assert_eq!(app.hovered, ProvinceId(27), "ツールチップが出る位置にポインタがあること");
        (app, text)
    }

    #[test]
    fn parses_dev_flag() {
        let a = |v: &[&str]| parse_dev_arg(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(a(&["--dev"]));
        assert!(a(&["--assets", "x", "--dev"]));
        assert!(!a(&["--assets", "x"]));
        assert!(!a(&[]));
    }

    #[test]
    fn ui_mode_defaults_to_player_and_f12_toggles_it_without_touching_the_world() {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        assert_eq!(app.ui_mode, UiMode::Player);
        app.run_line("tick 30");
        let (hash, before) = (app.world.state_hash(), format!("{:?}", app.world));

        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![key(egui::Key::F12)]);
        assert_eq!(app.ui_mode, UiMode::Developer);
        run_frame(&ctx, &mut app, vec![]);
        assert_eq!(app.world.state_hash(), hash, "開発者モードへの切替で state_hash は変わらない");
        run_frame(&ctx, &mut app, vec![key(egui::Key::F12)]);
        assert_eq!(app.ui_mode, UiMode::Player);
        // AppCommand 経由 (上部バーのチップと同じ経路)。
        app.run_app_command(AppCommand::ToggleDevMode, false);
        assert_eq!(app.ui_mode, UiMode::Developer);
        app.run_app_command(AppCommand::ToggleDevMode, false);
        assert_eq!(app.ui_mode, UiMode::Player);
        assert_eq!(app.world.state_hash(), hash, "何度切り替えても state_hash は変わらない");
        assert_eq!(format!("{:?}", app.world), before, "World そのものも変わらない");
        assert!(app.world.clock().tick == 30);
    }

    #[test]
    fn console_opens_only_in_developer_mode() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        run_frame(&ctx, &mut app, vec![key(egui::Key::F1)]);
        assert!(!app.console.open, "プレイヤーモードでは F1 でコンソールを開かない");

        run_frame(&ctx, &mut app, vec![key(egui::Key::F12)]);
        run_frame(&ctx, &mut app, vec![key(egui::Key::F1)]);
        assert!(app.console.open, "開発者モードでは F1 で開く");
        // プレイヤーモードに戻すとコンソールも閉じる。
        run_frame(&ctx, &mut app, vec![key(egui::Key::F12)]);
        assert_eq!(app.ui_mode, UiMode::Player);
        assert!(!app.console.open);
    }

    #[test]
    fn top_bar_hides_developer_controls_in_player_mode() {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        let player = {
            run_frame(&ctx, &mut app, vec![]);
            frame_text(&ctx, &mut app, vec![])
        };
        for hidden in ["リロード", "隣接線", "LUT転送", "ID転送", "コンソール", "状態ハッシュ", "開発者モード"] {
            assert!(!player.contains(hidden), "プレイヤーモードに `{hidden}` が出ている:\n{player}");
        }
        for shown in ["東日本連邦", "/47", "%", "1936-01-01 00:00"] {
            assert!(player.contains(shown), "`{shown}` がない:\n{player}");
        }
        assert!(!player.contains("(Country)") && !player.contains("(State)") && !player.contains("(Province)"), "{player}");

        app.ui_mode = UiMode::Developer;
        run_frame(&ctx, &mut app, vec![]);
        let dev = frame_text(&ctx, &mut app, vec![]);
        for shown in ["リロード", "隣接線", "LUT転送", "ID転送", "コンソール", "開発者モード"] {
            assert!(dev.contains(shown), "開発者モードに `{shown}` がない:\n{dev}");
        }
        let short = ui::short_hash(app.world.state_hash());
        assert!(dev.contains(&format!("状態ハッシュ {short}")), "state_hash の短縮表示:\n{dev}");
    }

    #[test]
    fn player_mode_does_not_display_internal_ids() {
        let (app, player) = panel_text(UiMode::Player);
        let (_, dev) = panel_text(UiMode::Developer);

        // 内部 ID (Province / State / Unit)・RGB・国タグ・戦闘 ID のいずれも出さない。
        let p13 = app.world.province(ProvinceId(13)).unwrap();
        let hex = gsg_core::format_rgb_hex(&p13.rgb);
        let state = app.world.state(p13.state_id.unwrap()).unwrap();
        let tag = app.world.realm(app.world.unit(UnitId(1)).unwrap().owner).unwrap().tag.clone();
        for hidden in [
            "ID ".to_string(),
            "#".to_string(),
            "RGB".to_string(),
            hex.clone(),
            tag.clone(),
            format!("({})", p13.id),
            format!("{} (ID", state.name),
        ] {
            assert!(!player.contains(&hidden), "プレイヤーモードに `{hidden}` が出ている:\n{player}");
        }
        // 表示そのものは出ている (空振りの検査にならないこと)。
        for shown in [p13.name.as_str(), state.name.as_str(), "第1歩兵師団", "愛知県"] {
            assert!(player.contains(shown), "プレイヤーモードに `{shown}` がない:\n{player}");
        }
        // 開発者モードでは従来どおり出る。
        for shown in ["ID ", hex.as_str(), tag.as_str(), "ユニット #1", "愛知県 (23)"] {
            assert!(dev.contains(shown), "開発者モードに `{shown}` がない:\n{dev}");
        }
    }

    #[test]
    fn player_mode_notices_do_not_contain_internal_ids() {
        let mut app = japan_app();
        app.run_line("war EJP WJP");
        app.selection.set_single(UnitId(1));
        app.order_selected_units_move(ProvinceId(27));
        let toast = app.last_notice().cloned().unwrap();
        assert!(!toast.error && toast.text.contains("大阪府へ移動を開始しました"), "{toast:?}");
        assert!(!toast.text.contains("(27)"), "{toast:?}");
        assert!(app.console.last_log().unwrap().text.contains("ユニット 1"), "コンソールは内部 ID つきのまま");

        // 非交戦国の領土 (交戦していないため進入できない理由を出す)。
        app.run_line("peace EJP WJP");
        app.order_selected_units_move(ProvinceId(27));
        let toast = app.last_notice().cloned().unwrap();
        assert!(toast.error && toast.text.contains("交戦していないため大阪府へ進入できません"), "{toast:?}");
        assert!(
            !toast.text.contains("ユニット 1") && !toast.text.contains("WJP") && !toast.text.contains("/ no path"),
            "{toast:?}"
        );

        // 戦闘の開始・決着通知。
        app.run_line("war EJP WJP");
        app.order_selected_units_move(ProvinceId(27));
        app.notices.clear();
        for _ in 0..200 {
            app.run_line("tick 1");
            if !app.world.battles().is_empty() {
                break;
            }
        }
        let toast = app.last_notice().cloned().expect("戦闘開始の通知");
        assert_eq!(toast.text, "大阪府で戦闘が開始されました", "{toast:?}");
        let battle = app.world.battles()[0].id;
        let dev_text = event_note(
            &app.world,
            &gsg_core::WorldEvent::BattleStarted { battle, province: ProvinceId(27) },
            UiMode::Developer,
        )
        .unwrap();
        assert_eq!(dev_text, format!("大阪府 (27)で戦闘 #{battle}が開始されました"));
    }

    #[test]
    fn recruit_and_match_end_notices_hide_internal_ids_in_player_mode() {
        use gsg_core::{Fixed, MatchEndReason, WorldEvent};
        let app = japan_app();
        let ejp = app.world.realm_by_tag("EJP").unwrap();
        let recruited = WorldEvent::UnitRecruited {
            unit: UnitId(9),
            owner: ejp,
            province: ProvinceId(23),
            cost: Fixed::from_int(15),
        };
        let player = event_note(&app.world, &recruited, UiMode::Player).unwrap();
        assert!(player.contains("東日本連邦") && player.contains("物資 15"), "{player}");
        assert!(!player.contains("EJP") && !player.contains("#9") && !player.contains("(23)"), "{player}");
        let dev = event_note(&app.world, &recruited, UiMode::Developer).unwrap();
        assert!(dev.contains("(EJP)") && dev.contains("#9") && dev.contains("(23)"), "{dev}");

        let ended = WorldEvent::MatchEnded { winner: Some(ejp), reason: MatchEndReason::TimeLimit };
        let player = event_note(&app.world, &ended, UiMode::Player).unwrap();
        assert_eq!(player, "期限に達しました。東日本連邦の勝利で決着しました");
        let none = WorldEvent::MatchEnded { winner: None, reason: MatchEndReason::Elimination };
        assert!(event_note(&app.world, &none, UiMode::Player).unwrap().contains("勝者なし"));
    }

    #[test]
    fn match_end_is_notified_on_the_hud() {
        use gsg_core::{MatchEndReason, WorldEvent};
        let mut app = japan_app();
        let ejp = app.world.realm_by_tag("EJP").unwrap();
        app.report_tick_events(&[WorldEvent::MatchEnded { winner: Some(ejp), reason: MatchEndReason::LandControl }]);
        let toast = app.last_notice().cloned().expect("決着の通知");
        assert!(!toast.error && toast.text.contains("東日本連邦の勝利"), "{toast:?}");
        assert!(app.console.last_log().unwrap().text.contains("(EJP)"));
    }

    #[test]
    fn ai_war_and_ai_notices_hide_internal_ids_in_player_mode() {
        use gsg_core::WorldEvent;
        let mut app = japan_app();
        let ejp = app.world.realm_by_tag("EJP").unwrap();
        let wjp = app.world.realm_by_tag("WJP").unwrap();
        let war = WorldEvent::WarDeclared { a: ejp, b: wjp };
        let player = event_note(&app.world, &war, UiMode::Player).unwrap();
        assert_eq!(player, "東日本連邦と西日本連合が戦争状態に入りました");
        let dev = event_note(&app.world, &war, UiMode::Developer).unwrap();
        assert!(dev.contains("(EJP)") && dev.contains("(WJP)"), "{dev}");

        let ai = WorldEvent::RealmAiChanged { realm: wjp, enabled: true };
        let player = event_note(&app.world, &ai, UiMode::Player).unwrap();
        assert_eq!(player, "西日本連合はAI が担当するようになりました");
        let off = WorldEvent::RealmAiChanged { realm: wjp, enabled: false };
        assert!(event_note(&app.world, &off, UiMode::Player).unwrap().contains("外れました"));

        // AI のコマンド拒否は開発者向け (プレイヤーモードでは通知しない)。
        let failed = WorldEvent::AiCommandFailed { realm: wjp, reason: "x".into() };
        assert_eq!(event_note(&app.world, &failed, UiMode::Player), None);
        assert!(event_note(&app.world, &failed, UiMode::Developer).unwrap().contains("(WJP)"));

        // AI の宣戦 (step の戻り値) は HUD とコンソールに出る。
        app.ui_mode = UiMode::Player;
        app.notices.clear();
        app.report_tick_events(&[war]);
        let toast = app.last_notice().cloned().expect("宣戦の通知");
        assert!(toast.error && toast.text == "東日本連邦と西日本連合が戦争状態に入りました", "{toast:?}");
        assert!(app.console.last_log().unwrap().text.contains("(EJP)"));
        app.notices.clear();
        app.report_tick_events(&[failed]);
        assert!(app.last_notice().is_none(), "プレイヤーモードでは AI の不具合を通知しない");
        assert!(app.console.last_log().unwrap().text.contains("拒否"));
    }

    #[test]
    fn ai_realms_run_inside_the_app_tick_and_report_their_actions() {
        let mut app = japan_app();
        app.run_line("ai WJP on");
        assert!(app.world.is_ai(app.world.realm_by_tag("WJP").unwrap()));
        app.run_line("war EJP WJP");
        let before = app.world.state_hash();
        app.run_line("tick 48");
        assert_ne!(app.world.state_hash(), before);
        assert!(!app.world.ai_orders().is_empty(), "WJP の AI が部隊を動かしている");
        app.run_line("realms");
        let log = app.console.log_texts();
        assert!(log.iter().any(|l| l.contains("WJP") && l.contains("[AI]")), "{log:?}");
        assert!(!log.iter().any(|l| l.contains("EJP") && l.contains("[AI]")), "{log:?}");
    }

    #[test]
    fn check_oversized_id_texture_deduplicates_resets_and_follows_language() {
        let mut app = make_test_app();
        let base_logs = app.console.log_texts().len();
        // 超過なしでは何も通知しない。
        app.check_oversized_id_texture();
        assert!(app.notices.is_empty());
        assert_eq!(app.console.log_texts().len(), base_logs);

        // 超過を検知したら 1 回だけ通知 (日本語)。
        app.gpu_stats.id_tex_oversized = Some(((5632, 2048), 4096));
        app.check_oversized_id_texture();
        assert_eq!(app.notices.len(), 1);
        assert!(app.notices[0].error);
        assert_eq!(
            app.notices[0].text,
            "地図画像 (5632×2048) が GPU の最大テクスチャサイズ (4096px) を超えているため表示できません"
        );
        assert_eq!(app.console.log_texts().len(), base_logs + 1);

        // 同じ値なら重複通知しない。
        app.check_oversized_id_texture();
        assert_eq!(app.notices.len(), 1);
        assert_eq!(app.console.log_texts().len(), base_logs + 1);

        // 正常マップで None に戻ったあと、再び超過したら英語表示で再通知する。
        app.gpu_stats.id_tex_oversized = None;
        app.check_oversized_id_texture();
        assert_eq!(app.notices.len(), 1);

        let en_table: BTreeMap<String, String> = serde_json::from_str(include_str!("../assets/loc/en.json"))
            .expect("en.json を読めること");
        ui::loc::set_active(Lang::En, &Arc::new(en_table));
        app.gpu_stats.id_tex_oversized = Some(((5632, 2048), 4096));
        app.check_oversized_id_texture();
        ui::loc::set_active(Lang::Ja, &Arc::default());

        assert_eq!(app.notices.len(), 2);
        assert_eq!(
            app.notices[1].text,
            "Map image (5632x2048) exceeds the GPU max texture size (4096px) and cannot be displayed."
        );
        assert_eq!(app.console.log_texts().len(), base_logs + 2);
    }
}
