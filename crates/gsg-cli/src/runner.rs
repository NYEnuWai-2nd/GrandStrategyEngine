//! `run` / `replay` サブコマンドの実行ロジックと JSON / 人間向け出力整形。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use gsg_core::{
    format_hash, load_from_dir, parse_console_line, CommandResult, ConsoleAction, Query, RealmId,
    ReplayError, ReplayLog, ReplayRecorder, World, WorldEvent, WorldSave,
};
use serde::Serialize;

use crate::args::{resolve_cmds, ObserveArgs, ReplayArgs, RunArgs, ScheduledCmd, ValidateArgs};

pub mod exit_code {
    pub const SUCCESS: i32 = 0;
    pub const ARG_OR_LOAD_ERROR: i32 = 1;
    pub const COMMAND_REJECTED: i32 = 2;
    pub const REPLAY_MISMATCH: i32 = 3;
    /// M4c-2: `observe` のバランスの基準を満たさなかった (集計は標準出力に出す)。
    pub const BALANCE_CHECK_FAILED: i32 = 4;
}

/// CLI 実行結果 (出力先と終了コードをテストからも検査できるよう構造化する)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliOutput {
    pub exit_code: i32,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
}

impl CliOutput {
    pub(crate) fn ok(stdout: String) -> Self {
        Self {
            exit_code: exit_code::SUCCESS,
            stdout: Some(stdout),
            stderr: None,
        }
    }

    pub fn err(exit_code: i32, stderr: impl Into<String>) -> Self {
        Self {
            exit_code,
            stdout: None,
            stderr: Some(stderr.into()),
        }
    }
}

#[derive(Serialize)]
struct RunReport {
    data_hash: String,
    /// `--load` 時は `null` (PRNG の状態はセーブデータから復元し、reseed しない)。
    seed: Option<u64>,
    start: StartInfo,
    end: EndInfo,
    checksums: Vec<ChecksumEntry>,
    applied: Vec<AppliedEntry>,
    rejected: Vec<RejectedEntry>,
    events: BTreeMap<String, u64>,
    /// M5a: スクリプトの診断の種類と出どころごとの件数 (`"on_action:on_monthly"` など。無ければ出さない)。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    diagnostics: BTreeMap<String, u64>,
}

#[derive(Serialize)]
struct StartInfo {
    tick: u64,
    date: String,
}

#[derive(Serialize)]
struct EndInfo {
    tick: u64,
    date: String,
    state_hash: String,
    /// `--dump-units` 指定時のみ。
    #[serde(skip_serializing_if = "Option::is_none")]
    units: Option<Vec<UnitDump>>,
    /// `--dump-battles` 指定時のみ。
    #[serde(skip_serializing_if = "Option::is_none")]
    battles: Option<Vec<BattleDump>>,
    /// `--dump-realms` 指定時のみ。
    #[serde(skip_serializing_if = "Option::is_none")]
    realms: Option<Vec<RealmDump>>,
    /// 決着している場合のみ (勝敗判定が有効なシナリオ)。
    #[serde(skip_serializing_if = "Option::is_none")]
    match_outcome: Option<MatchOutcomeDump>,
    /// `--eval` 指定時のみ (指定順)。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    evals: Vec<EvalDump>,
}

/// `--eval` 1 件の結果 (`value` か `error` のどちらか)。
#[derive(Serialize)]
struct EvalDump {
    expr: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// `--eval` の式 (`[@TAG:] <式>`。コンソールの `eval` と同じ書き方) を評価する。
fn eval_dumps(world: &World, specs: &[String]) -> Vec<EvalDump> {
    specs
        .iter()
        .map(|spec| {
            let result = match parse_console_line(world, &format!("eval {spec}")) {
                Ok(ConsoleAction::Query(Query::Eval { realm, expr })) => {
                    let bindings = realm.map(gsg_core::script::Bindings::realm).unwrap_or_default();
                    world
                        .eval_expr(&expr, bindings)
                        .map(|v| world.format_value(v))
                        .map_err(|e| e.to_string())
                }
                Ok(_) => Err("式として読めません".to_string()),
                Err(e) => Err(e.to_string()),
            };
            match result {
                Ok(v) => EvalDump { expr: spec.clone(), value: Some(v), error: None },
                Err(e) => EvalDump { expr: spec.clone(), value: None, error: Some(e) },
            }
        })
        .collect()
}

#[derive(Serialize)]
struct MatchOutcomeDump {
    /// 勝者のタグ (最上位 Realm が無いときだけ `null`)。
    winner: Option<String>,
    /// `land_control` / `elimination` / `time_limit`。
    reason: &'static str,
    tick: u64,
}

fn dump_match_outcome(world: &World) -> Option<MatchOutcomeDump> {
    world.match_outcome().map(|o| MatchOutcomeDump {
        winner: o.winner.map(|r| realm_tag(world, r)),
        reason: o.reason.as_str(),
        tick: o.tick,
    })
}

fn realm_tag(world: &World, id: RealmId) -> String {
    world
        .realm(id)
        .map_or_else(|| id.to_string(), |r| r.tag.clone())
}

#[derive(Serialize)]
struct RealmDump {
    id: u16,
    tag: String,
    /// 宗主のタグ (独立は `null`)。
    parent: Option<String>,
    /// 資源 (`Fixed` の文字列表現。資源の仕組みが無効なら常に `"0"`)。
    stockpile: String,
    /// 1 日あたりの収入 (`Fixed` の文字列表現。上限による頭打ちは含まない)。
    daily_income: String,
    /// 直接支配している陸プロヴィンスの数。
    controlled_land: u32,
    /// 最上位 Realm のみ: 陣営 (傀儡を含む) の陸地の支配率 (`Fixed` の文字列表現)。傀儡は `null`。
    side_land_ratio: Option<String>,
    /// M4d: 既定以外の資源の量 (資源の id → `Fixed` の文字列表現。資源が 1 つなら出力しない)。
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    resources: std::collections::BTreeMap<String, String>,
    /// 直接所有しているユニットの数。
    units: usize,
    /// AI 担当か。
    ai: bool,
}

fn dump_realms(world: &World) -> Vec<RealmDump> {
    let controlled = world.controlled_land_counts();
    world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0)
        .map(|r| RealmDump {
            id: r.id.0,
            tag: r.tag.clone(),
            parent: r.parent.map(|p| realm_tag(world, p)),
            stockpile: world.stockpile(r.id).to_string(),
            daily_income: world.daily_income(r.id).to_string(),
            controlled_land: controlled.get(usize::from(r.id.0)).copied().unwrap_or(0),
            side_land_ratio: r
                .parent
                .is_none()
                .then(|| world.side_land_ratio(r.id).to_string()),
            resources: world
                .catalog
                .resources
                .iter()
                .enumerate()
                .skip(1)
                .map(|(i, res)| {
                    (res.id.clone(), world.stockpile_of(r.id, gsg_core::ResourceId(i as u16)).to_string())
                })
                .collect(),
            units: world.units().iter().filter(|u| u.owner == r.id).count(),
            ai: world.is_ai(r.id),
        })
        .collect()
}

#[derive(Serialize)]
struct BattleDump {
    id: u32,
    province: u16,
    attackers: Vec<u32>,
    defenders: Vec<u32>,
    start_tick: u64,
}

fn dump_battles(world: &World) -> Vec<BattleDump> {
    world
        .battles()
        .iter()
        .map(|b| BattleDump {
            id: b.id.0,
            province: b.province.0,
            attackers: b.attackers.iter().map(|u| u.0).collect(),
            defenders: b.defenders.iter().map(|u| u.0).collect(),
            start_tick: b.start_tick,
        })
        .collect()
}

#[derive(Serialize)]
struct UnitDump {
    id: u32,
    /// 所有 Realm のタグ。
    owner: String,
    location: u16,
    /// 移動中なら最終目的地のプロヴィンス ID、停止中は `null`。
    moving_to: Option<u16>,
    /// 兵力 (`Fixed` の文字列表現)。
    strength: String,
    /// M4d: 部隊の種類の id (種類が 2 つ以上のシナリオだけ。それ以外は出力しない)。
    #[serde(skip_serializing_if = "Option::is_none")]
    unit_type: Option<String>,
}

fn dump_units(world: &World) -> Vec<UnitDump> {
    world
        .units()
        .iter()
        .map(|u| UnitDump {
            id: u.id.0,
            owner: world
                .realm(u.owner)
                .map_or_else(|| u.owner.to_string(), |r| r.tag.clone()),
            location: u.location.0,
            moving_to: u
                .movement
                .as_ref()
                .and_then(|mv| mv.path.last())
                .map(|p| p.0),
            strength: u.strength.to_string(),
            unit_type: (world.catalog.unit_types.len() >= 2)
                .then(|| world.catalog.unit_type(u.unit_type).id.clone()),
        })
        .collect()
}

#[derive(Serialize)]
struct ChecksumEntry {
    tick: u64,
    state_hash: String,
}

#[derive(Serialize)]
struct AppliedEntry {
    tick: u64,
    line: String,
    message: String,
}

#[derive(Serialize)]
struct RejectedEntry {
    tick: u64,
    line: String,
    error: String,
}

#[derive(Serialize)]
struct ReplayReport {
    ok: bool,
    data_hash: String,
    expected_data_hash: String,
    seed: u64,
    start_tick: u64,
    end_tick: u64,
    expected_end_state_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    actual_end_state_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    applied: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn event_kind_name(event: &WorldEvent) -> Option<&'static str> {
    match event {
        WorldEvent::StateOwnerChanged { .. } => Some("StateOwnerChanged"),
        WorldEvent::ProvinceControllerChanged { .. } => Some("ProvinceControllerChanged"),
        WorldEvent::ProvinceOwnerChanged { .. } => Some("ProvinceOwnerChanged"),
        WorldEvent::RealmParentChanged { .. } => Some("RealmParentChanged"),
        WorldEvent::RealmAnnexed { .. } => Some("RealmAnnexed"),
        WorldEvent::WorldReloaded => Some("WorldReloaded"),
        // TickAdvanced は毎 tick 発生するため集計から除外する。
        WorldEvent::TickAdvanced { .. } => None,
        WorldEvent::DayChanged { .. } => Some("DayChanged"),
        WorldEvent::MonthChanged { .. } => Some("MonthChanged"),
        WorldEvent::UnitSpawned { .. } => Some("UnitSpawned"),
        WorldEvent::UnitDisbanded { .. } => Some("UnitDisbanded"),
        WorldEvent::UnitMoveOrdered { .. } => Some("UnitMoveOrdered"),
        WorldEvent::UnitMoveCancelled { .. } => Some("UnitMoveCancelled"),
        WorldEvent::UnitMoved { .. } => Some("UnitMoved"),
        WorldEvent::UnitArrived { .. } => Some("UnitArrived"),
        WorldEvent::UnitMoveBlocked { .. } => Some("UnitMoveBlocked"),
        WorldEvent::WarDeclared { .. } => Some("WarDeclared"),
        WorldEvent::WarEnded { .. } => Some("WarEnded"),
        WorldEvent::PeaceConcluded { .. } => Some("PeaceConcluded"),
        WorldEvent::BattleStarted { .. } => Some("BattleStarted"),
        WorldEvent::UnitJoinedBattle { .. } => Some("UnitJoinedBattle"),
        WorldEvent::UnitLeftBattle { .. } => Some("UnitLeftBattle"),
        WorldEvent::UnitDestroyed { .. } => Some("UnitDestroyed"),
        WorldEvent::UnitRetreated { .. } => Some("UnitRetreated"),
        WorldEvent::UnitExpelled { .. } => Some("UnitExpelled"),
        WorldEvent::BattleEnded { .. } => Some("BattleEnded"),
        WorldEvent::UnitRecruited { .. } => Some("UnitRecruited"),
        WorldEvent::MatchEnded { .. } => Some("MatchEnded"),
        WorldEvent::RealmAiChanged { .. } => Some("RealmAiChanged"),
        WorldEvent::AiCommandFailed { .. } => Some("AiCommandFailed"),
        WorldEvent::RealmEliminated { .. } => Some("RealmEliminated"),
        WorldEvent::EventFired { .. } => Some("EventFired"),
        WorldEvent::EventOptionChosen { .. } => Some("EventOptionChosen"),
        WorldEvent::DecisionTaken { .. } => Some("DecisionTaken"),
        WorldEvent::ProjectStarted { .. } => Some("ProjectStarted"),
        WorldEvent::ProjectCompleted { .. } => Some("ProjectCompleted"),
        WorldEvent::ProjectCancelled { .. } => Some("ProjectCancelled"),
        WorldEvent::ScriptEffectFailed { .. } => Some("ScriptEffectFailed"),
        WorldEvent::ModifierAdded { .. } => Some("ModifierAdded"),
        WorldEvent::ModifierRemoved { .. } => Some("ModifierRemoved"),
        WorldEvent::PlaceModifierAdded { .. } => Some("PlaceModifierAdded"),
        WorldEvent::PlaceModifierRemoved { .. } => Some("PlaceModifierRemoved"),
        WorldEvent::BuildingChanged { .. } => Some("BuildingChanged"),
        WorldEvent::TemporaryCapitalChanged { .. } => Some("TemporaryCapitalChanged"),
        WorldEvent::PeaceProposed { .. } => Some("PeaceProposed"),
        WorldEvent::PeaceAnswered { .. } => Some("PeaceAnswered"),
        WorldEvent::AllianceProposed { .. } => Some("AllianceProposed"),
        WorldEvent::AllianceAnswered { .. } => Some("AllianceAnswered"),
        WorldEvent::AllianceFormed { .. } => Some("AllianceFormed"),
        WorldEvent::AllianceBroken { .. } => Some("AllianceBroken"),
        WorldEvent::AllianceCallToArms { .. } => Some("AllianceCallToArms"),
        WorldEvent::CoalitionJoined { .. } => Some("CoalitionJoined"),
        WorldEvent::CoalitionLeft { .. } => Some("CoalitionLeft"),
        WorldEvent::CoalitionDissolved { .. } => Some("CoalitionDissolved"),
        WorldEvent::CoalitionWarTriggered { .. } => Some("CoalitionWarTriggered"),
    }
}

fn record_events(counts: &mut BTreeMap<String, u64>, events: &[WorldEvent]) {
    for ev in events {
        if let Some(name) = event_kind_name(ev) {
            *counts.entry(name.to_string()).or_insert(0) += 1;
        }
    }
}

fn execute_console_line(
    world: &mut World,
    recorder: &mut ReplayRecorder,
    line: &str,
) -> Result<CommandResult, String> {
    let action = parse_console_line(world, line).map_err(|e| e.to_string())?;
    match action {
        ConsoleAction::Sim(cmd) => recorder.apply(world, cmd).map_err(|e| e.to_string()),
        ConsoleAction::Query(_) => Err(format!(
            "問い合わせコマンド `{line}` は `gsg-cli run` では拒否されます (状態変更コマンドのみ対応。ユニット一覧は `--dump-units`、戦闘は `--dump-battles`、資源・支配率は `--dump-realms`)"
        )),
    }
}

fn format_run_human(r: &RunReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "data_hash: {}", r.data_hash);
    match r.seed {
        Some(seed) => {
            let _ = writeln!(out, "seed: {seed}");
        }
        None => {
            let _ = writeln!(out, "seed: (セーブデータの PRNG 状態から継続)");
        }
    }
    let _ = writeln!(out, "start: tick {} ({})", r.start.tick, r.start.date);
    let _ = writeln!(
        out,
        "end:   tick {} ({}) state_hash={}",
        r.end.tick, r.end.date, r.end.state_hash
    );
    for e in &r.end.evals {
        match (&e.value, &e.error) {
            (Some(v), _) => {
                let _ = writeln!(out, "eval {} = {v}", e.expr);
            }
            (None, Some(err)) => {
                let _ = writeln!(out, "eval {} -> ERROR: {err}", e.expr);
            }
            (None, None) => {}
        }
    }
    if let Some(units) = &r.end.units {
        let _ = writeln!(out, "units ({}):", units.len());
        for u in units {
            let moving = u.moving_to.map_or_else(String::new, |p| format!(" -> {p}"));
            let ty = u.unit_type.as_ref().map_or_else(String::new, |t| format!(" type={t}"));
            let _ = writeln!(
                out,
                "  #{} {} @{} str={}{}{}",
                u.id, u.owner, u.location, u.strength, ty, moving
            );
        }
    }
    if let Some(battles) = &r.end.battles {
        let _ = writeln!(out, "battles ({}):", battles.len());
        for b in battles {
            let ids = |v: &[u32]| v.iter().map(|u| format!("#{u}")).collect::<Vec<_>>().join(",");
            let _ = writeln!(
                out,
                "  battle {} @{} attackers [{}] vs defenders [{}] since tick {}",
                b.id,
                b.province,
                ids(&b.attackers),
                ids(&b.defenders),
                b.start_tick
            );
        }
    }
    if let Some(realms) = &r.end.realms {
        let _ = writeln!(out, "realms ({}):", realms.len());
        for realm in realms {
            let parent = realm
                .parent
                .as_ref()
                .map_or_else(String::new, |p| format!(" (parent {p})"));
            let ratio = realm
                .side_land_ratio
                .as_ref()
                .map_or_else(String::new, |v| format!(" side_ratio={v}"));
            let _ = writeln!(
                out,
                "  {}{} stockpile={} income={}/day{} land={}{} units={}{}",
                realm.tag,
                parent,
                realm.stockpile,
                realm.daily_income,
                realm.resources.iter().map(|(k, v)| format!(" {k}={v}")).collect::<String>(),
                realm.controlled_land,
                ratio,
                realm.units,
                if realm.ai { " ai" } else { "" }
            );
        }
    }
    if let Some(m) = &r.end.match_outcome {
        let _ = writeln!(
            out,
            "match: winner={} reason={} tick={}",
            m.winner.as_deref().unwrap_or("-"),
            m.reason,
            m.tick
        );
    }
    if !r.checksums.is_empty() {
        let _ = writeln!(out, "checksums ({}):", r.checksums.len());
        for c in &r.checksums {
            let _ = writeln!(out, "  tick {}: {}", c.tick, c.state_hash);
        }
    }
    if !r.applied.is_empty() {
        let _ = writeln!(out, "applied ({}):", r.applied.len());
        for a in &r.applied {
            let _ = writeln!(out, "  @{} `{}` -> {}", a.tick, a.line, a.message);
        }
    }
    if !r.rejected.is_empty() {
        let _ = writeln!(out, "rejected ({}):", r.rejected.len());
        for rej in &r.rejected {
            let _ = writeln!(out, "  @{} `{}` -> ERROR: {}", rej.tick, rej.line, rej.error);
        }
    }
    if !r.events.is_empty() {
        let summary: Vec<String> = r.events.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let _ = writeln!(out, "events: {}", summary.join(", "));
    }
    out.trim_end().to_string()
}

pub fn execute_run(args: &RunArgs, assets_dir: &Path) -> CliOutput {
    let mut world = match load_from_dir(assets_dir) {
        Ok(w) => w,
        Err(e) => return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, format!("アセット読み込み失敗: {e}")),
    };

    if let Some(load_path) = &args.load {
        if let Err(e) = load_save_file(&mut world, load_path) {
            return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, e);
        }
    }

    let start_tick = world.clock().tick;
    let mut scheduled = match resolve_cmds(&args.cmds, start_tick, args.ticks) {
        Ok(cmds) => cmds,
        Err(e) => return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, e),
    };
    // `--ai-all` / `--player`: 開始 tick の先頭に `ai <TAG> on` を差し込む (リプレイに SetRealmAi として残る)。
    match ai_setup_lines(&world, args) {
        Ok(lines) => {
            let setup = lines.into_iter().map(|line| ScheduledCmd {
                tick: start_tick,
                line,
            });
            scheduled.splice(0..0, setup);
        }
        Err(e) => return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, e),
    }
    let end_tick = start_tick + args.ticks;
    let data_hash = world.data_hash();
    let start_date = world.format_datetime();

    // `--load` 時は PRNG をセーブの状態から続ける (reseed すると止めずに実行した場合と食い違う)。
    // リプレイの start_tick はセーブの tick になる。
    let (mut recorder, report_seed) = if args.load.is_some() {
        (ReplayRecorder::resume(&world, world.scenario().seed), None)
    } else {
        let seed = args.seed.unwrap_or(world.scenario().seed);
        (ReplayRecorder::start(&mut world, seed), Some(seed))
    };
    let mut cmd_idx = 0;
    let mut checksums = Vec::new();
    let mut applied = Vec::new();
    let mut rejected = Vec::new();
    let mut events = BTreeMap::new();
    let mut strict_failed = false;
    // `--dump-ai`: 記録はシミュレーションに影響しない (state_hash / リプレイは同じ)。
    let mut ai_lines = String::new();
    if args.dump_ai.is_some() {
        world.set_ai_trace(true);
    }
    // `--diagnostics`: ロード時 (`on_startup`) の分から順に JSON Lines にする。記録は状態に影響しない。
    let mut diag_lines = String::new();
    let flush_diagnostics = |world: &mut World, out: &mut String| {
        if args.diagnostics.is_some() {
            push_jsonl(out, &world.take_diagnostics());
        }
    };
    flush_diagnostics(&mut world, &mut diag_lines);

    loop {
        let tick = world.clock().tick;
        while let Some(cmd) = scheduled.get(cmd_idx).filter(|c| c.tick == tick) {
            cmd_idx += 1;
            match execute_console_line(&mut world, &mut recorder, &cmd.line) {
                Ok(res) => {
                    record_events(&mut events, &res.events);
                    applied.push(AppliedEntry {
                        tick,
                        line: cmd.line.clone(),
                        message: res.message,
                    });
                }
                Err(err) => {
                    rejected.push(RejectedEntry {
                        tick,
                        line: cmd.line.clone(),
                        error: err,
                    });
                    if args.strict {
                        strict_failed = true;
                        break;
                    }
                }
            }
        }

        if strict_failed {
            break;
        }

        if tick >= end_tick {
            if args.checksum_every.is_some() {
                checksums.push(ChecksumEntry {
                    tick,
                    state_hash: format_hash(world.state_hash()),
                });
            }
            break;
        }

        if let Some(every) = args.checksum_every {
            let elapsed = tick - start_tick;
            if elapsed > 0 && elapsed.is_multiple_of(every) {
                checksums.push(ChecksumEntry {
                    tick,
                    state_hash: format_hash(world.state_hash()),
                });
            }
        }

        let step_events = world.step();
        record_events(&mut events, &step_events);
        flush_diagnostics(&mut world, &mut diag_lines);
        for entry in world.take_ai_trace() {
            ai_lines.push_str(&serde_json::to_string(&entry).expect("AiTraceEntry は常に JSON 化できる"));
            ai_lines.push('\n');
        }
    }

    let replay_log = recorder.finish(&world);
    let report = RunReport {
        data_hash: format_hash(data_hash),
        seed: report_seed,
        start: StartInfo {
            tick: start_tick,
            date: start_date,
        },
        end: EndInfo {
            tick: world.clock().tick,
            date: world.format_datetime(),
            state_hash: format_hash(replay_log.end_state_hash),
            units: args.dump_units.then(|| dump_units(&world)),
            battles: args.dump_battles.then(|| dump_battles(&world)),
            realms: args.dump_realms.then(|| dump_realms(&world)),
            match_outcome: dump_match_outcome(&world),
            evals: eval_dumps(&world, &args.evals),
        },
        checksums,
        applied,
        rejected,
        events,
        diagnostics: world.diagnostic_counts().clone(),
    };

    if strict_failed {
        let last = report.rejected.last().expect("strict_failed は 1 件以上拒否されたときのみ真");
        let err_msg = format!(
            "コマンド拒否 (--strict): tick {} `{}`: {}",
            last.tick, last.line, last.error
        );
        return CliOutput {
            exit_code: exit_code::COMMAND_REJECTED,
            stdout: if args.json {
                Some(serde_json::to_string_pretty(&report).expect("RunReport は常に JSON 化できる"))
            } else {
                None
            },
            stderr: Some(err_msg),
        };
    }

    if let Some(out_path) = &args.replay_out {
        if let Err(e) = std::fs::write(out_path, format!("{}\n", replay_log.to_json_pretty())) {
            return CliOutput::err(
                exit_code::ARG_OR_LOAD_ERROR,
                format!("リプレイファイル `{}` の書き込みに失敗: {e}", out_path.display()),
            );
        }
    }

    if let Some(out_path) = &args.dump_ai {
        if let Err(e) = std::fs::write(out_path, &ai_lines) {
            return CliOutput::err(
                exit_code::ARG_OR_LOAD_ERROR,
                format!("AI の記録 `{}` の書き込みに失敗: {e}", out_path.display()),
            );
        }
    }

    if let Some(out_path) = &args.diagnostics {
        flush_diagnostics(&mut world, &mut diag_lines);
        if let Err(e) = std::fs::write(out_path, &diag_lines) {
            return CliOutput::err(
                exit_code::ARG_OR_LOAD_ERROR,
                format!("診断の記録 `{}` の書き込みに失敗: {e}", out_path.display()),
            );
        }
    }

    if let Some(out_path) = &args.save_out {
        let save = world.to_save();
        if let Err(e) = std::fs::write(out_path, format!("{}\n", save.to_json_pretty())) {
            return CliOutput::err(
                exit_code::ARG_OR_LOAD_ERROR,
                format!("セーブファイル `{}` の書き込みに失敗: {e}", out_path.display()),
            );
        }
    }

    let stdout = if args.json {
        serde_json::to_string_pretty(&report).expect("RunReport は常に JSON 化できる")
    } else {
        format_run_human(&report)
    };
    CliOutput::ok(stdout)
}

/// 診断を 1 件 1 行の JSON にして足す。
fn push_jsonl(out: &mut String, entries: &[gsg_core::ScriptDiagnostic]) {
    for d in entries {
        out.push_str(&serde_json::to_string(d).expect("ScriptDiagnostic は常に JSON 化できる"));
        out.push('\n');
    }
}

/// `observe --diagnostics`: 局ごとの診断を `seed` を先頭に足した JSON Lines にする (シード順)。
fn observe_diagnostics_jsonl(report: &gsg_cli::observe::ObserveReport) -> String {
    #[derive(Serialize)]
    struct Line<'a> {
        seed: u64,
        #[serde(flatten)]
        diagnostic: &'a gsg_core::ScriptDiagnostic,
    }
    let mut out = String::new();
    for g in &report.games {
        for d in &g.diagnostics {
            let line = Line { seed: g.seed, diagnostic: d };
            out.push_str(&serde_json::to_string(&line).expect("診断は常に JSON 化できる"));
            out.push('\n');
        }
    }
    out
}

/// `--ai-all` / `--player <TAG>` を、開始 tick に適用するコンソール行 (`ai <TAG> on`) にする。
/// 既に AI 担当の Realm は省く (リプレイに無駄な行を残さない)。`--player` の陣営は最上位 Realm が
/// 同じ Realm (傀儡を含む) で、それ以外がすべて AI 担当になる。
fn ai_setup_lines(world: &World, args: &RunArgs) -> Result<Vec<String>, String> {
    let player_side = match &args.player {
        Some(tag) => Some(world.top_realm(
            world
                .realm_by_tag(tag)
                .filter(|r| r.0 != 0)
                .ok_or_else(|| format!("`--player` の国タグ `{tag}` は存在しません"))?,
        )),
        None if args.ai_all => None,
        None => return Ok(Vec::new()),
    };
    Ok(world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0 && !world.is_ai(r.id))
        .filter(|r| player_side.is_none_or(|side| world.top_realm(r.id) != side))
        .map(|r| format!("ai {} on", r.tag))
        .collect())
}

/// `--load`: セーブデータ JSON を読み、`world` に復元する (失敗時は `world` を変えない)。
fn load_save_file(world: &mut World, path: &Path) -> Result<(), String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| format!("セーブファイル `{}` を読み込めません: {e}", path.display()))?;
    let save = WorldSave::from_json(&raw)
        .map_err(|e| format!("セーブファイル `{}` の JSON 解析に失敗: {e}", path.display()))?;
    world
        .apply_save(&save)
        .map_err(|e| format!("セーブファイル `{}` を復元できません: {e}", path.display()))
}

pub fn execute_replay(args: &ReplayArgs, assets_dir: &Path) -> CliOutput {
    let raw = match std::fs::read_to_string(&args.replay) {
        Ok(s) => s,
        Err(e) => {
            return CliOutput::err(
                exit_code::ARG_OR_LOAD_ERROR,
                format!("リプレイファイル `{}` を読み込めません: {e}", args.replay.display()),
            );
        }
    };
    let log = match ReplayLog::from_json(&raw) {
        Ok(l) => l,
        Err(e) => {
            return CliOutput::err(
                exit_code::ARG_OR_LOAD_ERROR,
                format!("リプレイファイル `{}` の JSON 解析に失敗: {e}", args.replay.display()),
            );
        }
    };

    let mut world = match load_from_dir(assets_dir) {
        Ok(w) => w,
        Err(e) => {
            return CliOutput::err(
                exit_code::ARG_OR_LOAD_ERROR,
                format!("アセット読み込み失敗: {e}"),
            );
        }
    };

    let actual_data_hash = world.data_hash();
    match ReplayLog::run(&mut world, &log) {
        Ok(outcome) => {
            let report = ReplayReport {
                ok: true,
                data_hash: format_hash(actual_data_hash),
                expected_data_hash: format_hash(log.data_hash),
                seed: log.seed,
                start_tick: log.start_tick,
                end_tick: outcome.end_tick,
                expected_end_state_hash: format_hash(log.end_state_hash),
                actual_end_state_hash: Some(format_hash(outcome.end_state_hash)),
                applied: Some(outcome.applied),
                error: None,
            };
            let stdout = if args.json {
                serde_json::to_string_pretty(&report).expect("ReplayReport は常に JSON 化できる")
            } else {
                format!(
                    "REPLAY OK: data_hash={} seed={} ticks={}..={} end_state_hash={} applied={}",
                    report.data_hash,
                    report.seed,
                    report.start_tick,
                    report.end_tick,
                    format_hash(outcome.end_state_hash),
                    outcome.applied
                )
            };
            CliOutput::ok(stdout)
        }
        Err(err) => {
            let code = match err {
                ReplayError::UnsupportedFormatVersion { .. }
                | ReplayError::InvalidTickRange { .. }
                | ReplayError::MalformedLog { .. } => exit_code::ARG_OR_LOAD_ERROR,
                ReplayError::DataHashMismatch { .. }
                | ReplayError::StartTickMismatch { .. }
                | ReplayError::CommandRejected { .. }
                | ReplayError::StateHashMismatch { .. } => exit_code::REPLAY_MISMATCH,
            };
            let actual_state_hash = match &err {
                ReplayError::StateHashMismatch { actual, .. } => Some(format_hash(*actual)),
                _ => None,
            };
            let report = ReplayReport {
                ok: false,
                data_hash: format_hash(actual_data_hash),
                expected_data_hash: format_hash(log.data_hash),
                seed: log.seed,
                start_tick: log.start_tick,
                end_tick: log.end_tick,
                expected_end_state_hash: format_hash(log.end_state_hash),
                actual_end_state_hash: actual_state_hash,
                applied: None,
                error: Some(err.to_string()),
            };
            CliOutput {
                exit_code: code,
                stdout: if args.json {
                    Some(
                        serde_json::to_string_pretty(&report)
                            .expect("ReplayReport は常に JSON 化できる"),
                    )
                } else {
                    None
                },
                stderr: Some(format!("リプレイ失敗: {err}")),
            }
        }
    }
}

/// `observe` (M4c-1): 勝率集計。集計そのものはライブラリの [`gsg_cli::observe`]。
pub fn execute_observe(args: &ObserveArgs, assets_dir: &Path) -> CliOutput {
    let config = gsg_cli::observe::ObserveConfig {
        seed_from: args.seed_from,
        seed_to: args.seed_to,
        max_days: args.days,
        timing: args.timing,
        jobs: args.jobs,
        timeline_every: args.timeline,
        checks: gsg_cli::observe::BalanceChecks {
            max_win_share_permille: args.max_win_share,
            max_undecided_permille: args.max_undecided,
            max_errors: args.max_errors,
        },
        diagnostics: args.diagnostics.is_some(),
    };
    match gsg_cli::observe::observe(assets_dir, &config) {
        Ok(report) => {
            if let Some(path) = &args.diagnostics {
                if let Err(e) = std::fs::write(path, observe_diagnostics_jsonl(&report)) {
                    return CliOutput::err(
                        exit_code::ARG_OR_LOAD_ERROR,
                        format!("診断の記録 `{}` の書き込みに失敗: {e}", path.display()),
                    );
                }
            }
            let mut out = CliOutput::ok(if args.json {
                serde_json::to_string_pretty(&report).expect("ObserveReport は常に JSON 化できる")
            } else {
                gsg_cli::observe::format_human(&report)
            });
            if !report.checks_passed() {
                out.exit_code = exit_code::BALANCE_CHECK_FAILED;
                out.stderr = Some("バランスの基準を満たしませんでした (checks を見てください)".to_string());
            }
            out
        }
        Err(e) => CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, e),
    }
}

fn format_validate_human(report: &gsg_cli::validate::ValidateReport) -> String {
    let mut out = String::new();
    let s = &report.stats;
    let _ = writeln!(
        out,
        "{}: provinces={} (land={}, sea={}, lake={}, impassable={}), states={}, realms={}, land_components={}",
        if report.ok { "OK" } else { "ERROR" },
        s.provinces,
        s.land,
        s.sea,
        s.lake,
        s.impassable,
        s.states,
        s.realms,
        s.land_components
    );
    for error in &report.errors {
        let _ = writeln!(out, "  ERROR: {error}");
    }
    let _ = writeln!(out, "warnings: {}", report.warnings.len());
    for warning in &report.warnings {
        match warning.province {
            Some(id) => {
                let _ = writeln!(
                    out,
                    "  [{}] province {}: {}",
                    warning.kind, id, warning.message
                );
            }
            None => {
                let _ = writeln!(out, "  [{}] {}", warning.kind, warning.message);
            }
        }
    }
    out.trim_end().to_string()
}

/// `validate`: マップ自動バリデータ。検証そのものはライブラリの [`gsg_cli::validate`]。
pub fn execute_validate(args: &ValidateArgs, assets_dir: &Path) -> CliOutput {
    let (_, report) = match gsg_cli::validate::validate_world(assets_dir) {
        Ok(loaded) => loaded,
        Err(error) => {
            let message = format!("アセット読み込み失敗: {error}");
            if !args.json {
                return CliOutput::err(exit_code::ARG_OR_LOAD_ERROR, message);
            }
            let report = gsg_cli::validate::ValidateReport {
                ok: false,
                errors: vec![message],
                warnings: Vec::new(),
                stats: gsg_cli::validate::ValidateStats::default(),
            };
            return CliOutput {
                exit_code: exit_code::ARG_OR_LOAD_ERROR,
                stdout: Some(
                    serde_json::to_string_pretty(&report)
                        .expect("ValidateReport は常に JSON 化できる"),
                ),
                stderr: None,
            };
        }
    };

    let stdout = if args.json {
        serde_json::to_string_pretty(&report).expect("ValidateReport は常に JSON 化できる")
    } else {
        format_validate_human(&report)
    };
    CliOutput::ok(stdout)
}
