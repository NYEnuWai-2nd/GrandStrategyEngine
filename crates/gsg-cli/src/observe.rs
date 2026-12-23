//! 勝率集計 `gsg-cli observe` (M4c-1)。
//!
//! 複数シードで AI 対 AI の対局をヘッドレスに走らせ、勝者・終局理由・決着日数・陣営ごとの生存と
//! 最大支配数・戦争の一覧・資源の枯渇と上限張り付きの日数を集計する。
//!
//! # 決定論
//! - 各局は `gsg-cli run --seed <s> --ai-all` と同じ手順で始める (シードで PRNG を初期化し、開始 tick に
//!   AI 担当でない Realm を `ai <TAG> on` で AI 担当にする)。決着した日 (勝敗判定の日次処理を含む tick)
//!   で止めるので、`gsg-cli run --seed <s> --ai-all --ticks <end_tick - start_tick>` の `end.state_hash` は
//!   各局の `end_state_hash` と一致する。
//! - 集計は整数と `BTreeMap` だけで行い、同じシード群なら JSON 出力はバイト単位で一致する。
//!   実行時間 (`--timing`) だけは実行環境で変わるので、指定したときだけ別の欄 `timing` に出す。
//!
//! # M4c-2 (長期オブザーバー)
//! - `--years` で 1 局の上限を年単位で指定する (100 年オブザーバーは `--years 100`)。
//! - `--jobs <n>` で局を並列に走らせる。各局は独立した `World` で走り、結果はシード順に並べるので
//!   出力は `--jobs` に依らずバイト単位で一致する。
//! - `--timeline <日>` で各局の陣営ごとの陸地の数をその間隔で記録する (勢力の推移を見る)。
//! - イベント・決定 (M4b-2) の発火・実行回数と効果の失敗 (`script_errors`) を数える。
//!   イベントの無いシナリオでは、これらの欄は出力に現れない。
//! - M5a: `on_actions` の種類ごとの発火回数 (`on_actions_fired`) を数える。`ObserveConfig::diagnostics`
//!   (`--diagnostics <file>`) を立てると、各局のスクリプトの診断 ([`GameReport::diagnostics`]) も集める
//!   (JSON の報告には出さず、CLI が JSON Lines のファイルにする)。
//! - M5b Step 2: 戦争ごとの終わり方 (`peace` = 講和などの `WarEnded` / `elimination` = 片方が脱落したまま /
//!   `ongoing` = 局の終わりにまだ続いている) と日数を数え、`summary.wars` に分布を出す。講和の提案と応答
//!   (`PeaceProposed` / `PeaceAnswered`) の回数と、成立した講和の条件も数える。
//! - `--max-win-share` などの基準を指定すると `checks` に合否を出し、外れたら終了コード 4 を返す
//!   (データを変えるたびにバランスを自動で確かめるため)。
//!
//! # 再利用
//! `gsg-mcp` からも呼べるよう、ライブラリの関数 [`observe`] として置く (I/O はしない)。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::path::Path;
use std::time::Instant;

use gsg_core::{
    format_hash, load_from_dir, parse_console_line, ConsoleAction, Fixed, RealmId, ReplayRecorder,
    ScriptDiagnostic, World, WorldEvent,
};
use serde::Serialize;

/// 集計の設定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObserveConfig {
    /// 最初のシード (含む)。
    pub seed_from: u64,
    /// 最後のシード (含む)。
    pub seed_to: u64,
    /// 1 局の最大日数 (省略時は `rules.max_days + 1`、`max_days` が無ければ [`DEFAULT_MAX_DAYS`])。
    pub max_days: Option<u64>,
    /// 実行時間を測って `timing` に出す。
    pub timing: bool,
    /// 並列に走らせる局の数 (0 と 1 は逐次)。結果には影響しない。
    pub jobs: usize,
    /// 陸地の数の推移を記録する間隔 (日)。
    pub timeline_every: Option<u64>,
    /// バランスの基準。
    pub checks: BalanceChecks,
    /// M5a: 各局のスクリプトの診断を [`GameReport::diagnostics`] に集める。結果の JSON は変わらない。
    pub diagnostics: bool,
}

impl Default for ObserveConfig {
    fn default() -> Self {
        Self {
            seed_from: 0,
            seed_to: 0,
            max_days: None,
            timing: false,
            jobs: 1,
            timeline_every: None,
            checks: BalanceChecks::default(),
            diagnostics: false,
        }
    }
}

/// バランスの基準 (割合は千分率)。指定したものだけ検査する。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BalanceChecks {
    /// 1 陣営の勝ちが全局に占める割合の上限。
    pub max_win_share_permille: Option<u64>,
    /// 決着しなかった局 (時間切れ・未決着) の割合の上限。
    pub max_undecided_permille: Option<u64>,
    /// 効果の失敗 (`script_errors`) と AI のコマンドの失敗の合計の上限。
    pub max_errors: Option<u64>,
}

/// 並列に走らせる局の数の上限。
pub const MAX_JOBS: usize = 64;

/// `rules.max_days` が無いシナリオで 1 局を打ち切る日数。
pub const DEFAULT_MAX_DAYS: u64 = 3650;
/// 1 回に集計できるシードの数の上限 (誤指定で何時間も回らないように)。
pub const MAX_SEEDS: u64 = 10_000;

/// 集計結果 (JSON の最上位)。
#[derive(Clone, Debug, Serialize)]
pub struct ObserveReport {
    pub data_hash: String,
    pub seeds: [u64; 2],
    pub max_days: u64,
    pub summary: Summary,
    pub games: Vec<GameReport>,
    /// バランスの基準の合否 (基準を指定したときだけ)。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CheckResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<Timing>,
}

impl ObserveReport {
    /// 基準をすべて満たしたか (基準が無ければ真)。
    pub fn checks_passed(&self) -> bool {
        self.checks.iter().all(|c| c.passed)
    }
}

/// バランスの基準 1 つの結果。
#[derive(Clone, Debug, Serialize)]
pub struct CheckResult {
    pub name: String,
    pub limit: u64,
    pub value: u64,
    pub passed: bool,
    /// 値の内訳 (例: どの陣営の勝ちか)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

/// 全局の集計。
#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub games: u64,
    /// 決着した局 (時間切れを含む。`max_days` までに決着しなかった局は数えない)。
    pub decided: u64,
    /// 勝者の国タグ → 勝った局数 (決着しなかった局と勝者なしは `"-"`)。
    pub winners: BTreeMap<String, u64>,
    /// 終局理由 → 局数 (決着しなかった局は `"undecided"`)。
    pub reasons: BTreeMap<String, u64>,
    /// 決着日数 (決着した局の、開始からの日数)。
    pub end_day: Option<DayStats>,
    /// 陣営ごとの集計 (国タグ順)。
    pub realms: BTreeMap<String, RealmSummary>,
    /// AI のコマンドが拒否された回数の合計 (AI の不具合の目印。通常 0)。
    pub ai_command_failed: u64,
    /// M4c-2: 効果の失敗 (`ScriptEffectFailed`) の合計。
    #[serde(skip_serializing_if = "is_zero")]
    pub script_errors: u64,
    /// M4c-2: イベントの id ごとの発火回数の合計。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub events_fired: BTreeMap<String, u64>,
    /// M4c-2: 決定の id ごとの実行回数の合計。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub decisions_taken: BTreeMap<String, u64>,
    /// M5b Step 2: 戦争の終わり方と日数。
    pub wars: WarSummary,
    /// M6 Step 2: 外交の集計 (外交有効シナリオでは 0 件でも `Some`、無効なら `None` で出力にも出ない)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diplomacy: Option<DiplomacySummary>,
}

/// M6 Step 2: 1 局の外交イベント件数。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DiplomacyCounts {
    pub alliances_formed: u64,
    /// `BreakAlliance` だけでなく三角同盟の自動解消 (`AllianceBroken`) も含む。
    pub alliances_broken: u64,
    pub alliance_calls_to_arms: u64,
    pub coalitions_joined: u64,
    pub coalitions_dissolved: u64,
    pub coalition_wars_triggered: u64,
}

impl DiplomacyCounts {
    pub fn is_zero(&self) -> bool {
        self.alliances_formed == 0
            && self.alliances_broken == 0
            && self.alliance_calls_to_arms == 0
            && self.coalitions_joined == 0
            && self.coalitions_dissolved == 0
            && self.coalition_wars_triggered == 0
    }
}

/// M6 Step 2: 全局の外交の集計 (すべて整数。平均は ×10 切り捨て)。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DiplomacySummary {
    pub games_with_alliance: u64,
    pub games_with_coalition: u64,
    pub alliances_formed: u64,
    pub alliances_formed_mean_x10: u64,
    /// `BreakAlliance` だけでなく三角同盟の自動解消 (`AllianceBroken`) も含む。
    pub alliances_broken: u64,
    pub alliance_calls_to_arms: u64,
    pub coalitions_joined: u64,
    pub coalitions_joined_mean_x10: u64,
    pub coalitions_dissolved: u64,
    pub coalition_wars_triggered: u64,
}

/// M5b Step 2: 全局の戦争の集計。
#[derive(Clone, Debug, Serialize, Default)]
pub struct WarSummary {
    pub declared: u64,
    /// 局の途中で終わった戦争 (`WarEnded`。AI 対 AI では講和)。
    pub peace: u64,
    /// 局の終わりに残っていて、片方が脱落していた戦争。
    pub elimination: u64,
    /// 局の終わりにまだ続いていた戦争 (どちらも脱落していない)。
    pub ongoing: u64,
    /// 終わった戦争 (講和と脱落) の日数 (脱落は脱落した日まで)。
    pub duration: Option<DayStats>,
    /// 講和で終わった戦争の日数。
    pub peace_duration: Option<DayStats>,
    /// 局の終わりに続いていた戦争の、その時点までの日数。
    pub ongoing_duration: Option<DayStats>,
    /// 成立した講和の条件 (`white` / `cede`) → 回数 (`PeaceAnswered` の受諾)。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub peace_terms: BTreeMap<String, u64>,
    /// 講和の応答の理由 (`<受諾 accept|拒否 reject>:<理由のコード>`) → 回数。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub peace_answers: BTreeMap<String, u64>,
    /// プレイヤーへの講和の提案 (`PeaceProposed`) の回数。
    #[serde(skip_serializing_if = "is_zero")]
    pub proposals_to_player: u64,
}

/// 日数の分布 (整数。平均は 0.1 日単位の切り捨て)。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct DayStats {
    pub min: u64,
    pub p25: u64,
    pub median: u64,
    pub p75: u64,
    pub max: u64,
    /// 平均 × 10 (0.1 日単位、切り捨て)。
    pub mean_x10: u64,
}

/// 陣営 1 つの全局の集計。
#[derive(Clone, Debug, Serialize, Default)]
pub struct RealmSummary {
    pub wins: u64,
    /// 局の終わりまで脱落しなかった局数。
    pub survived: u64,
    /// 最大支配プロヴィンス数の平均 × 10 (切り捨て)。
    pub max_provinces_mean_x10: u64,
    /// 最大支配プロヴィンス数の最大。
    pub max_provinces_best: u32,
    /// 戦争に加わった局数。
    pub games_at_war: u64,
    /// 資源が 1 未満だった日数の合計 (資源の仕組みが無効なら 0)。
    pub stockpile_empty_days: u64,
    /// 資源が上限に張り付いていた日数の合計 (上限が無ければ 0)。
    pub stockpile_capped_days: u64,
    /// M7d-1: 完了したプロジェクトの数の合計 (`projects.json` のあるシナリオだけ。0 件でも出す)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projects_completed: Option<u64>,
    /// M7d-2: 終了時に使っていた施設のレベルの、全局の合計 (`buildings.json` のあるシナリオだけ。施設の id ごと)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buildings: Option<BTreeMap<String, u64>>,
}

/// 1 局の結果。
#[derive(Clone, Debug, Serialize)]
pub struct GameReport {
    pub seed: u64,
    /// 勝者の国タグ (決着しなかった・勝者なしは `None`)。
    pub winner: Option<String>,
    /// 終局理由 (`land_control` / `elimination` / `time_limit`。決着しなかったら `None`)。
    pub reason: Option<String>,
    /// 決着した日 (開始からの日数)。決着しなかった局は打ち切った日。
    pub end_day: u64,
    pub start_tick: u64,
    pub end_tick: u64,
    pub end_state_hash: String,
    /// 陣営ごと (最上位 Realm、国タグ順)。
    pub realms: Vec<RealmGameReport>,
    /// 宣戦 (日付順。同じ日は発生順)。
    pub wars: Vec<WarReport>,
    pub battles: u64,
    pub recruited: u64,
    /// 支配者が変わった回数 (`ProvinceControllerChanged`。前線の動きの目安)。
    pub captures: u64,
    /// プロヴィンス ID ごとの支配者が変わった回数 (変わらなかった土地は出さない)。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub captures_by_province: BTreeMap<u16, u64>,
    pub ai_command_failed: u64,
    /// M4c-2: 効果の失敗の回数。
    #[serde(skip_serializing_if = "is_zero")]
    pub script_errors: u64,
    /// M4c-2: イベントの id ごとの発火回数。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub events_fired: BTreeMap<String, u64>,
    /// M4c-2: 決定の id ごとの実行回数。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub decisions_taken: BTreeMap<String, u64>,
    /// M4c-2: 陸地の数の推移 (`--timeline` を指定したときだけ)。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub timeline: Vec<TimelinePoint>,
    /// M5a: `on_actions` の種類ごとの実行回数 (陣営ごとに 1 回と数える。ロード時の `on_startup` を含む)。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub on_actions_fired: BTreeMap<String, u64>,
    /// M5a: スクリプトの診断 (`ObserveConfig::diagnostics` のときだけ。古い順)。JSON の報告には出さない。
    #[serde(skip)]
    pub diagnostics: Vec<ScriptDiagnostic>,
    /// M5b Step 2: 成立した講和の条件 → 回数。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub peace_terms: BTreeMap<String, u64>,
    /// M5b Step 2: 講和の応答の理由 → 回数。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub peace_answers: BTreeMap<String, u64>,
    /// M5b Step 2: プレイヤーへの講和の提案の回数。
    #[serde(skip_serializing_if = "is_zero")]
    pub proposals_to_player: u64,
    /// M6 Step 2: 外交イベントの回数 (すべて 0 なら出力に出ない)。
    #[serde(skip_serializing_if = "DiplomacyCounts::is_zero")]
    pub diplomacy: DiplomacyCounts,
}

/// 陸地の数の推移の 1 点。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct TimelinePoint {
    pub day: u64,
    /// 国タグ → 陣営 (属国を含む) の陸地の数。
    pub lands: BTreeMap<String, u32>,
}

/// 1 局の陣営 1 つ。
#[derive(Clone, Debug, Serialize)]
pub struct RealmGameReport {
    pub tag: String,
    /// 脱落した日 (陸地 0 かつ部隊 0 を初めて満たした日)。脱落しなかったら `None`。
    pub eliminated_day: Option<u64>,
    pub max_provinces: u32,
    pub final_provinces: u32,
    pub stockpile_empty_days: u64,
    pub stockpile_capped_days: u64,
    /// M4c-2: この陣営が実行した決定の数。
    #[serde(skip_serializing_if = "is_zero")]
    pub decisions_taken: u64,
    /// M7d-1: この陣営が完了したプロジェクトの数 (`projects.json` のあるシナリオだけ。0 件でも出す)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projects_completed: Option<u64>,
    /// M7d-2: 終了時に使っていた施設のレベルの合計 (`buildings.json` のあるシナリオだけ。施設の id ごと。0 も出す)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buildings: Option<BTreeMap<String, u64>>,
}

/// 宣戦 1 件。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct WarReport {
    pub day: u64,
    pub a: String,
    pub b: String,
    /// M5b Step 2: 終わった日 (`peace` は `WarEnded` の日、`elimination` は脱落した日。`ongoing` は `None`)。
    pub end_day: Option<u64>,
    /// M5b Step 2: 終わり方 (`peace` / `elimination` / `ongoing`)。
    pub ended_by: &'static str,
}

/// 実行時間 (`--timing`。決定論の対象外)。
#[derive(Clone, Debug, Serialize)]
pub struct Timing {
    pub total_ms: u64,
    /// ゲーム内 1 年 (365 日) あたりの実行時間 (ミリ秒)。
    pub ms_per_year: u64,
}

/// `assets_dir` のシナリオで `config` のシード群を集計する。
pub fn observe(assets_dir: &Path, config: &ObserveConfig) -> Result<ObserveReport, String> {
    if config.seed_from > config.seed_to {
        return Err(format!(
            "シードの範囲が逆です: {}..{}",
            config.seed_from, config.seed_to
        ));
    }
    let count = config.seed_to - config.seed_from + 1;
    if count > MAX_SEEDS {
        return Err(format!("シードは 1 回に {MAX_SEEDS} 個までです (指定: {count} 個)"));
    }
    let base = load_from_dir(assets_dir).map_err(|e| format!("アセット読み込み失敗: {e}"))?;
    let max_days = config.max_days.unwrap_or_else(|| {
        base.scenario()
            .rules
            .max_days
            .map_or(DEFAULT_MAX_DAYS, |d| u64::from(d) + 1)
    });
    if max_days == 0 {
        return Err("`--days` には 1 以上を指定してください".to_string());
    }
    if config.timeline_every == Some(0) {
        return Err("`--timeline` には 1 以上を指定してください".to_string());
    }
    let started = Instant::now();
    let games = run_games(&base, config, max_days)?;
    let total_days: u64 = games.iter().map(|g| g.end_day.max(1)).sum();
    let timing = config.timing.then(|| {
        let total_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Timing {
            total_ms,
            ms_per_year: total_ms.saturating_mul(365) / total_days.max(1),
        }
    });
    let summary = summarize(&games, base.diplomacy_rules().is_some());
    let checks = run_checks(&summary, &config.checks);
    Ok(ObserveReport {
        data_hash: format_hash(base.data_hash()),
        seeds: [config.seed_from, config.seed_to],
        max_days,
        summary,
        games,
        checks,
        timing,
    })
}

/// シード群を走らせ、シード順に並べて返す。`jobs` が 2 以上なら局ごとにスレッドへ配る
/// (各局は自分の `World` の複製だけを触るので、結果は逐次と同じ)。
fn run_games(base: &World, config: &ObserveConfig, max_days: u64) -> Result<Vec<GameReport>, String> {
    let seeds: Vec<u64> = (config.seed_from..=config.seed_to).collect();
    let jobs = config.jobs.clamp(1, MAX_JOBS).min(seeds.len().max(1));
    if jobs <= 1 {
        return seeds
            .iter()
            .map(|&seed| run_game(base.clone(), seed, max_days, config.timeline_every, config.diagnostics))
            .collect();
    }
    let next = AtomicU64::new(0);
    let results: Mutex<Vec<Option<Result<GameReport, String>>>> =
        Mutex::new((0..seeds.len()).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                let Some(&seed) = seeds.get(i) else { break };
                let r = run_game(base.clone(), seed, max_days, config.timeline_every, config.diagnostics);
                results.lock().expect("結果の表のロック")[i] = Some(r);
            });
        }
    });
    results
        .into_inner()
        .expect("結果の表のロック")
        .into_iter()
        .map(|r| r.expect("全シードを走らせた"))
        .collect()
}

/// 基準を検査する。
fn run_checks(s: &Summary, c: &BalanceChecks) -> Vec<CheckResult> {
    let mut out = Vec::new();
    let games = s.games.max(1);
    if let Some(limit) = c.max_win_share_permille {
        let (tag, wins) = s
            .realms
            .iter()
            .map(|(t, r)| (t.clone(), r.wins))
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
            .unwrap_or_else(|| ("-".to_string(), 0));
        let value = wins * 1000 / games;
        out.push(CheckResult {
            name: "max_win_share_permille".to_string(),
            limit,
            value,
            passed: value <= limit,
            detail: Some(format!("{tag} {wins}/{}", s.games)),
        });
    }
    if let Some(limit) = c.max_undecided_permille {
        let undecided = s.games - s.decided + s.reasons.get("time_limit").copied().unwrap_or(0);
        let value = undecided * 1000 / games;
        out.push(CheckResult {
            name: "max_undecided_permille".to_string(),
            limit,
            value,
            passed: value <= limit,
            detail: Some(format!("{undecided}/{}", s.games)),
        });
    }
    if let Some(limit) = c.max_errors {
        let value = s.script_errors + s.ai_command_failed;
        out.push(CheckResult {
            name: "max_errors".to_string(),
            limit,
            value,
            passed: value <= limit,
            detail: Some(format!(
                "script_errors={} ai_command_failed={}",
                s.script_errors, s.ai_command_failed
            )),
        });
    }
    out
}

/// 最上位 Realm (ID 0 を除く、ID 昇順)。
fn top_realms(world: &World) -> Vec<RealmId> {
    world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0 && r.parent.is_none())
        .map(|r| r.id)
        .collect()
}

fn tag_of(world: &World, id: RealmId) -> String {
    world
        .realm(id)
        .map_or_else(|| id.0.to_string(), |r| r.tag.clone())
}

/// 1 局ぶんの陣営の集計中の値。
struct Tracker {
    realm: RealmId,
    eliminated_day: Option<u64>,
    max_provinces: u32,
    empty_days: u64,
    capped_days: u64,
    decisions: u64,
    projects: u64,
}

fn run_game(
    mut world: World,
    seed: u64,
    max_days: u64,
    timeline_every: Option<u64>,
    keep_diagnostics: bool,
) -> Result<GameReport, String> {
    let mut recorder = ReplayRecorder::start(&mut world, seed);
    // `gsg-cli run --ai-all` と同じ順 (Realm の並び順) に `ai <TAG> on` を適用する。
    let setup: Vec<String> = world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0 && !world.is_ai(r.id))
        .map(|r| format!("ai {} on", r.tag))
        .collect();
    for line in setup {
        match parse_console_line(&world, &line).map_err(|e| e.to_string())? {
            ConsoleAction::Sim(cmd) => {
                recorder
                    .apply(&mut world, cmd)
                    .map_err(|e| format!("`{line}` を適用できません: {e}"))?;
            }
            ConsoleAction::Query(_) => return Err(format!("`{line}` は状態変更コマンドではありません")),
        }
    }
    let start_tick = world.clock().tick;
    let start_day = world.clock().day_index();
    let mut trackers: Vec<Tracker> = top_realms(&world)
        .into_iter()
        .map(|realm| Tracker {
            realm,
            eliminated_day: None,
            max_provinces: 0,
            empty_days: 0,
            capped_days: 0,
            decisions: 0,
            projects: 0,
        })
        .collect();
    sample_provinces(&world, &mut trackers);
    let mut wars: Vec<WarReport> = Vec::new();
    // M5b Step 2: 続いている戦争 (`(a, b)` → `wars` の添字)。
    let mut open_wars: BTreeMap<(RealmId, RealmId), usize> = BTreeMap::new();
    let mut peace_terms: BTreeMap<String, u64> = BTreeMap::new();
    let mut peace_answers: BTreeMap<String, u64> = BTreeMap::new();
    let mut proposals_to_player = 0u64;
    let mut diplomacy = DiplomacyCounts::default();
    let (mut battles, mut recruited, mut failed) = (0u64, 0u64, 0u64);
    let mut captures_by_province: BTreeMap<u16, u64> = BTreeMap::new();
    let mut script_errors = 0u64;
    let mut events_fired: BTreeMap<String, u64> = BTreeMap::new();
    let mut decisions_taken: BTreeMap<String, u64> = BTreeMap::new();
    let mut timeline = Vec::new();
    if timeline_every.is_some() {
        timeline.push(timeline_point(&world, &trackers, 0));
    }
    let resources = world.resources_enabled();
    let cap = world.scenario().rules.max_stockpile;
    loop {
        let events = world.step();
        let day = world.clock().day_index() - start_day;
        for ev in &events {
            match ev {
                WorldEvent::WarDeclared { a, b } => {
                    open_wars.insert((*a, *b), wars.len());
                    wars.push(WarReport {
                        day,
                        a: tag_of(&world, *a),
                        b: tag_of(&world, *b),
                        end_day: None,
                        ended_by: "ongoing",
                    });
                }
                WorldEvent::WarEnded { a, b } => {
                    if let Some(i) = open_wars.remove(&(*a, *b)) {
                        wars[i].end_day = Some(day);
                        wars[i].ended_by = "peace";
                    }
                }
                WorldEvent::PeaceProposed { .. } => proposals_to_player += 1,
                WorldEvent::PeaceAnswered {
                    terms,
                    accepted,
                    reason,
                    ..
                } => {
                    if *accepted {
                        *peace_terms.entry(terms.console_name().to_string()).or_insert(0) += 1;
                    }
                    let key = format!("{}:{}", if *accepted { "accept" } else { "reject" }, reason.code());
                    *peace_answers.entry(key).or_insert(0) += 1;
                }
                WorldEvent::AllianceFormed { .. } => diplomacy.alliances_formed += 1,
                WorldEvent::AllianceBroken { .. } => diplomacy.alliances_broken += 1,
                WorldEvent::AllianceCallToArms { .. } => diplomacy.alliance_calls_to_arms += 1,
                WorldEvent::CoalitionJoined { .. } => diplomacy.coalitions_joined += 1,
                WorldEvent::CoalitionDissolved { .. } => diplomacy.coalitions_dissolved += 1,
                WorldEvent::CoalitionWarTriggered { .. } => diplomacy.coalition_wars_triggered += 1,
                WorldEvent::BattleStarted { .. } => battles += 1,
                WorldEvent::UnitRecruited { .. } => recruited += 1,
                WorldEvent::ProvinceControllerChanged { province, .. } => {
                    *captures_by_province.entry(province.0).or_insert(0) += 1;
                }
                WorldEvent::AiCommandFailed { .. } => failed += 1,
                WorldEvent::ScriptEffectFailed { .. } => script_errors += 1,
                WorldEvent::EventFired { event, .. } => {
                    *events_fired.entry(event.clone()).or_insert(0) += 1;
                }
                WorldEvent::DecisionTaken { realm, decision } => {
                    *decisions_taken.entry(decision.clone()).or_insert(0) += 1;
                    if let Some(t) = trackers.iter_mut().find(|t| t.realm == *realm) {
                        t.decisions += 1;
                    }
                }
                WorldEvent::ProjectCompleted { realm, .. } => {
                    if let Some(t) = trackers.iter_mut().find(|t| t.realm == *realm) {
                        t.projects += 1;
                    }
                }
                // 脱落はコアの判定 (World::is_realm_eliminated) が日次処理で 1 回だけ出すイベントで数える。
                WorldEvent::RealmEliminated { realm } => {
                    if let Some(t) = trackers.iter_mut().find(|t| t.realm == *realm) {
                        t.eliminated_day.get_or_insert(day);
                    }
                }
                _ => {}
            }
        }
        let new_day = events.iter().any(|e| matches!(e, WorldEvent::DayChanged { .. }));
        if new_day {
            sample_provinces(&world, &mut trackers);
            for t in &mut trackers {
                if resources {
                    let s = world.stockpile(t.realm);
                    if s < Fixed::ONE {
                        t.empty_days += 1;
                    }
                    if cap.is_some_and(|c| s >= c) {
                        t.capped_days += 1;
                    }
                }
            }
        }
        let finished = world.match_outcome().is_some() || day >= max_days;
        if let Some(every) = timeline_every {
            if new_day && (day.is_multiple_of(every) || finished) {
                timeline.push(timeline_point(&world, &trackers, day));
            }
        }
        if finished {
            break;
        }
    }
    // M5b Step 2: 局の終わりに残っている戦争は、片方が脱落していれば `elimination` (脱落した日まで)。
    for (&(a, b), &i) in &open_wars {
        let elim = |r: RealmId| trackers.iter().find(|t| t.realm == r).and_then(|t| t.eliminated_day);
        if let Some(d) = [elim(a), elim(b)].into_iter().flatten().min() {
            wars[i].end_day = Some(d.max(wars[i].day));
            wars[i].ended_by = "elimination";
        }
    }
    let log = recorder.finish(&world);
    let on_actions_fired: BTreeMap<String, u64> = world
        .diagnostic_counts()
        .iter()
        .filter_map(|(k, &n)| k.strip_prefix("on_action:").map(|a| (a.to_string(), n)))
        .collect();
    let diagnostics = if keep_diagnostics {
        world.take_diagnostics()
    } else {
        Vec::new()
    };
    let counts = world.side_land_counts();
    let outcome = world.match_outcome().copied();
    let buildings = world.buildings();
    let building_totals = buildings.is_present().then(|| world.building_totals());
    let realms = {
        let mut list: Vec<RealmGameReport> = trackers
            .iter()
            .map(|t| RealmGameReport {
                tag: tag_of(&world, t.realm),
                eliminated_day: t.eliminated_day,
                max_provinces: t.max_provinces,
                final_provinces: counts.get(usize::from(t.realm.0)).copied().unwrap_or(0),
                stockpile_empty_days: t.empty_days,
                stockpile_capped_days: t.capped_days,
                decisions_taken: t.decisions,
                projects_completed: world.projects().is_present().then_some(t.projects),
                buildings: building_totals.as_ref().map(|all| {
                    let levels = all.get(usize::from(t.realm.0)).cloned().unwrap_or_default();
                    buildings.buildings().iter().map(|b| b.id.clone()).zip(levels).collect()
                }),
            })
            .collect();
        list.sort_by(|a, b| a.tag.cmp(&b.tag));
        list
    };
    Ok(GameReport {
        seed,
        winner: outcome.and_then(|o| o.winner).map(|w| tag_of(&world, w)),
        reason: outcome.map(|o| o.reason.as_str().to_string()),
        end_day: world.clock().day_index() - start_day,
        start_tick,
        end_tick: world.clock().tick,
        end_state_hash: format_hash(log.end_state_hash),
        realms,
        wars,
        battles,
        recruited,
        captures: captures_by_province.values().sum(),
        captures_by_province,
        ai_command_failed: failed,
        script_errors,
        events_fired,
        decisions_taken,
        timeline,
        on_actions_fired,
        diagnostics,
        peace_terms,
        peace_answers,
        proposals_to_player,
        diplomacy,
    })
}

fn timeline_point(world: &World, trackers: &[Tracker], day: u64) -> TimelinePoint {
    let counts = world.side_land_counts();
    TimelinePoint {
        day,
        lands: trackers
            .iter()
            .map(|t| {
                (
                    tag_of(world, t.realm),
                    counts.get(usize::from(t.realm.0)).copied().unwrap_or(0),
                )
            })
            .collect(),
    }
}

fn sample_provinces(world: &World, trackers: &mut [Tracker]) {
    let counts = world.side_land_counts();
    for t in trackers {
        let n = counts.get(usize::from(t.realm.0)).copied().unwrap_or(0);
        t.max_provinces = t.max_provinces.max(n);
    }
}

fn percentile(sorted: &[u64], num: usize, den: usize) -> u64 {
    // 最近傍順位法 (ceil(p × n) 番目、1 始まり)。
    let n = sorted.len();
    let rank = (num * n).div_ceil(den).max(1);
    sorted[rank.min(n) - 1]
}

fn summarize(games: &[GameReport], diplomacy_enabled: bool) -> Summary {
    let mut winners = BTreeMap::new();
    let mut reasons = BTreeMap::new();
    let mut end_days = Vec::new();
    let mut realms: BTreeMap<String, RealmSummary> = BTreeMap::new();
    let mut max_sum: BTreeMap<String, u64> = BTreeMap::new();
    let mut failed = 0;
    let mut script_errors = 0;
    let mut events_fired: BTreeMap<String, u64> = BTreeMap::new();
    let mut decisions_taken: BTreeMap<String, u64> = BTreeMap::new();
    let mut wars = WarSummary::default();
    let mut diplomacy_sum = DiplomacySummary::default();
    let (mut ended_days, mut peace_days, mut ongoing_days) = (Vec::new(), Vec::new(), Vec::new());
    for g in games {
        if g.diplomacy.alliances_formed > 0 {
            diplomacy_sum.games_with_alliance += 1;
        }
        if g.diplomacy.coalitions_joined > 0 {
            diplomacy_sum.games_with_coalition += 1;
        }
        diplomacy_sum.alliances_formed += g.diplomacy.alliances_formed;
        diplomacy_sum.alliances_broken += g.diplomacy.alliances_broken;
        diplomacy_sum.alliance_calls_to_arms += g.diplomacy.alliance_calls_to_arms;
        diplomacy_sum.coalitions_joined += g.diplomacy.coalitions_joined;
        diplomacy_sum.coalitions_dissolved += g.diplomacy.coalitions_dissolved;
        diplomacy_sum.coalition_wars_triggered += g.diplomacy.coalition_wars_triggered;
        for w in &g.wars {
            wars.declared += 1;
            let len = w.end_day.unwrap_or(g.end_day).saturating_sub(w.day);
            match w.ended_by {
                "peace" => {
                    wars.peace += 1;
                    peace_days.push(len);
                    ended_days.push(len);
                }
                "elimination" => {
                    wars.elimination += 1;
                    ended_days.push(len);
                }
                _ => {
                    wars.ongoing += 1;
                    ongoing_days.push(len);
                }
            }
        }
        for (k, v) in &g.peace_terms {
            *wars.peace_terms.entry(k.clone()).or_insert(0) += v;
        }
        for (k, v) in &g.peace_answers {
            *wars.peace_answers.entry(k.clone()).or_insert(0) += v;
        }
        wars.proposals_to_player += g.proposals_to_player;
        failed += g.ai_command_failed;
        script_errors += g.script_errors;
        for (k, v) in &g.events_fired {
            *events_fired.entry(k.clone()).or_insert(0) += v;
        }
        for (k, v) in &g.decisions_taken {
            *decisions_taken.entry(k.clone()).or_insert(0) += v;
        }
        let reason = g.reason.clone().unwrap_or_else(|| "undecided".to_string());
        *reasons.entry(reason).or_insert(0) += 1;
        if g.reason.is_some() {
            end_days.push(g.end_day);
            *winners
                .entry(g.winner.clone().unwrap_or_else(|| "-".to_string()))
                .or_insert(0) += 1;
        }
        for r in &g.realms {
            let s = realms.entry(r.tag.clone()).or_default();
            if g.winner.as_deref() == Some(r.tag.as_str()) {
                s.wins += 1;
            }
            if r.eliminated_day.is_none() {
                s.survived += 1;
            }
            s.max_provinces_best = s.max_provinces_best.max(r.max_provinces);
            *max_sum.entry(r.tag.clone()).or_insert(0) += u64::from(r.max_provinces);
            if g.wars.iter().any(|w| w.a == r.tag || w.b == r.tag) {
                s.games_at_war += 1;
            }
            s.stockpile_empty_days += r.stockpile_empty_days;
            s.stockpile_capped_days += r.stockpile_capped_days;
            if let Some(n) = r.projects_completed {
                *s.projects_completed.get_or_insert(0) += n;
            }
            if let Some(levels) = &r.buildings {
                let sum = s.buildings.get_or_insert_with(BTreeMap::new);
                for (id, n) in levels {
                    *sum.entry(id.clone()).or_insert(0) += n;
                }
            }
        }
    }
    let n = games.len() as u64;
    for (tag, s) in &mut realms {
        s.max_provinces_mean_x10 = max_sum.get(tag).copied().unwrap_or(0) * 10 / n.max(1);
    }
    let decided = end_days.len() as u64;
    let end_day = day_stats(end_days);
    wars.duration = day_stats(ended_days);
    wars.peace_duration = day_stats(peace_days);
    wars.ongoing_duration = day_stats(ongoing_days);
    let diplomacy = diplomacy_enabled.then(|| {
        diplomacy_sum.alliances_formed_mean_x10 =
            diplomacy_sum.alliances_formed * 10 / n.max(1);
        diplomacy_sum.coalitions_joined_mean_x10 =
            diplomacy_sum.coalitions_joined * 10 / n.max(1);
        diplomacy_sum
    });
    Summary {
        games: n,
        decided,
        winners,
        reasons,
        end_day,
        realms,
        ai_command_failed: failed,
        script_errors,
        events_fired,
        decisions_taken,
        wars,
        diplomacy,
    }
}

/// 日数の分布 (空なら `None`)。
fn day_stats(mut days: Vec<u64>) -> Option<DayStats> {
    days.sort_unstable();
    (!days.is_empty()).then(|| DayStats {
        min: days[0],
        p25: percentile(&days, 1, 4),
        median: percentile(&days, 1, 2),
        p75: percentile(&days, 3, 4),
        max: days[days.len() - 1],
        mean_x10: days.iter().sum::<u64>() * 10 / days.len() as u64,
    })
}

fn x10(v: u64) -> String {
    format!("{}.{}", v / 10, v % 10)
}

/// 人が読むテキスト表示。
pub fn format_human(r: &ObserveReport) -> String {
    use std::fmt::Write as _;
    let s = &r.summary;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "data_hash: {}\nシード: {}..{} ({} 局、1 局の上限 {} 日)",
        r.data_hash, r.seeds[0], r.seeds[1], s.games, r.max_days
    );
    let _ = writeln!(out, "決着: {} / {} 局", s.decided, s.games);
    let join = |m: &BTreeMap<String, u64>| {
        m.iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let _ = writeln!(out, "勝者: {}", join(&s.winners));
    let _ = writeln!(out, "終局理由: {}", join(&s.reasons));
    if let Some(d) = &s.end_day {
        let _ = writeln!(
            out,
            "決着日数: 最小 {} / 25% {} / 中央 {} / 75% {} / 最大 {} / 平均 {}",
            d.min,
            d.p25,
            d.median,
            d.p75,
            d.max,
            x10(d.mean_x10)
        );
    }
    let w = &s.wars;
    let stats = |d: &Option<DayStats>| {
        d.as_ref().map_or_else(
            || "-".to_string(),
            |d| format!("最小 {} / 25% {} / 中央 {} / 75% {} / 最大 {}", d.min, d.p25, d.median, d.p75, d.max),
        )
    };
    let _ = writeln!(
        out,
        "戦争: 宣戦 {} / 講和 {} / 脱落 {} / 継続中 {}",
        w.declared, w.peace, w.elimination, w.ongoing
    );
    let _ = writeln!(out, "  終わった戦争の日数: {}", stats(&w.duration));
    let _ = writeln!(out, "  講和までの日数: {}", stats(&w.peace_duration));
    let _ = writeln!(out, "  継続中の戦争の日数: {}", stats(&w.ongoing_duration));
    if !w.peace_terms.is_empty() {
        let _ = writeln!(out, "  講和の条件: {}", join(&w.peace_terms));
    }
    if !w.peace_answers.is_empty() {
        let _ = writeln!(out, "  講和の応答: {}", join(&w.peace_answers));
    }
    if w.proposals_to_player > 0 {
        let _ = writeln!(out, "  プレイヤーへの提案: {}", w.proposals_to_player);
    }
    if let Some(d) = &s.diplomacy {
        let _ = writeln!(
            out,
            "外交: 同盟 締結 {} (発生 {} 局 / 平均 {}) / 破棄 {} / 防衛参戦 {} | 包囲網 加入 {} (発生 {} 局 / 平均 {}) / 解散 {} / 参戦 {}",
            d.alliances_formed,
            d.games_with_alliance,
            x10(d.alliances_formed_mean_x10),
            d.alliances_broken,
            d.alliance_calls_to_arms,
            d.coalitions_joined,
            d.games_with_coalition,
            x10(d.coalitions_joined_mean_x10),
            d.coalitions_dissolved,
            d.coalition_wars_triggered
        );
    }
    let _ = writeln!(out, "AiCommandFailed: {}", s.ai_command_failed);
    if s.script_errors > 0 {
        let _ = writeln!(out, "効果の失敗: {}", s.script_errors);
    }
    if !s.events_fired.is_empty() {
        let _ = writeln!(out, "イベント: {}", join(&s.events_fired));
    }
    if !s.decisions_taken.is_empty() {
        let _ = writeln!(out, "決定: {}", join(&s.decisions_taken));
    }
    let projects: BTreeMap<String, u64> = s
        .realms
        .iter()
        .filter_map(|(tag, x)| Some((tag.clone(), x.projects_completed?)))
        .collect();
    if !projects.is_empty() {
        let _ = writeln!(out, "完了したプロジェクト: {}", join(&projects));
    }
    for (tag, x) in &s.realms {
        if let Some(levels) = x.buildings.as_ref().filter(|l| !l.is_empty()) {
            let _ = writeln!(out, "終了時の施設 {tag}: {}", join(levels));
        }
    }
    let _ = writeln!(out, "\n陣営       勝ち 生存 戦争 最大支配(平均/最大) 資源枯渇日 上限日");
    for (tag, x) in &s.realms {
        let _ = writeln!(
            out,
            "{tag:<10} {:>4} {:>4} {:>4} {:>8} / {:<6} {:>10} {:>6}",
            x.wins,
            x.survived,
            x.games_at_war,
            x10(x.max_provinces_mean_x10),
            x.max_provinces_best,
            x.stockpile_empty_days,
            x.stockpile_capped_days
        );
    }
    let _ = writeln!(out, "\nシード 勝者     理由          日数  end_state_hash      最初の宣戦");
    for g in &r.games {
        let first_war = g
            .wars
            .first()
            .map_or_else(|| "-".to_string(), |w| format!("{}日 {}-{}", w.day, w.a, w.b));
        let _ = writeln!(
            out,
            "{:>6} {:<8} {:<13} {:>5}  {}  {}",
            g.seed,
            g.winner.as_deref().unwrap_or("-"),
            g.reason.as_deref().unwrap_or("undecided"),
            g.end_day,
            g.end_state_hash,
            first_war
        );
    }
    if !r.checks.is_empty() {
        let _ = writeln!(out, "\nバランスの基準:");
        for c in &r.checks {
            let _ = writeln!(
                out,
                "  {} {}: {} (上限 {}){}",
                if c.passed { "OK  " } else { "NG  " },
                c.name,
                c.value,
                c.limit,
                c.detail.as_deref().map(|d| format!(" [{d}]")).unwrap_or_default()
            );
        }
    }
    if let Some(t) = &r.timing {
        let _ = writeln!(out, "\n実行時間: {} ms ({} ms/year)", t.total_ms, t.ms_per_year);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_nearest_rank() {
        let v = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        assert_eq!(percentile(&v, 1, 2), 5);
        assert_eq!(percentile(&v, 1, 4), 3);
        assert_eq!(percentile(&v, 3, 4), 8);
        assert_eq!(percentile(&[7], 1, 2), 7);
    }

    #[test]
    fn x10_formats_one_decimal() {
        assert_eq!(x10(123), "12.3");
        assert_eq!(x10(5), "0.5");
    }

    fn empty_game(seed: u64, diplomacy: DiplomacyCounts) -> GameReport {
        GameReport {
            seed,
            winner: None,
            reason: None,
            end_day: 10,
            start_tick: 0,
            end_tick: 240,
            end_state_hash: "0x0".to_string(),
            realms: Vec::new(),
            wars: Vec::new(),
            battles: 0,
            recruited: 0,
            captures: 0,
            captures_by_province: BTreeMap::new(),
            ai_command_failed: 0,
            script_errors: 0,
            events_fired: BTreeMap::new(),
            decisions_taken: BTreeMap::new(),
            timeline: Vec::new(),
            on_actions_fired: BTreeMap::new(),
            diagnostics: Vec::new(),
            peace_terms: BTreeMap::new(),
            peace_answers: BTreeMap::new(),
            proposals_to_player: 0,
            diplomacy,
        }
    }

    #[test]
    fn summarize_diplomacy_presence_matches_flag() {
        let zero = vec![empty_game(0, DiplomacyCounts::default())];
        let disabled = summarize(&zero, false);
        assert!(disabled.diplomacy.is_none());
        let disabled_json = serde_json::to_value(&disabled).unwrap();
        assert!(disabled_json.get("diplomacy").is_none());

        let enabled_zero = summarize(&zero, true);
        let d0 = enabled_zero.diplomacy.as_ref().expect("外交有効時は 0 件でも Some");
        assert_eq!(d0.alliances_formed, 0);
        assert_eq!(d0.games_with_alliance, 0);
        let enabled_json = serde_json::to_value(&enabled_zero).unwrap();
        assert!(enabled_json.get("diplomacy").is_some());
        let game_json = serde_json::to_value(&zero[0]).unwrap();
        assert!(game_json.get("diplomacy").is_none());

        let games = vec![
            empty_game(
                1,
                DiplomacyCounts {
                    alliances_formed: 2,
                    alliances_broken: 1,
                    alliance_calls_to_arms: 1,
                    coalitions_joined: 3,
                    coalitions_dissolved: 1,
                    coalition_wars_triggered: 2,
                },
            ),
            empty_game(2, DiplomacyCounts::default()),
        ];
        let s = summarize(&games, true);
        let d = s.diplomacy.expect("Some");
        assert_eq!(d.games_with_alliance, 1);
        assert_eq!(d.games_with_coalition, 1);
        assert_eq!(d.alliances_formed, 2);
        assert_eq!(d.alliances_formed_mean_x10, 10);
        assert_eq!(d.coalitions_joined, 3);
        assert_eq!(d.coalitions_joined_mean_x10, 15);
        assert_eq!(d.alliances_broken, 1);
        assert_eq!(d.alliance_calls_to_arms, 1);
        assert_eq!(d.coalitions_dissolved, 1);
        assert_eq!(d.coalition_wars_triggered, 2);
    }
}
