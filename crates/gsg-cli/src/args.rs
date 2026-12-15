//! CLI 引数の手書きパーサー、`--cmd` 解決・安定ソート、`--assets` 探索。

use std::path::{Path, PathBuf};

/// ヘルプ表示の対象。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpTarget {
    General,
    Run,
    Replay,
    Validate,
    Observe,
}

/// パース済みの CLI サブコマンド。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliCommand {
    Help(HelpTarget),
    Run(RunArgs),
    Replay(ReplayArgs),
    Validate(ValidateArgs),
    Observe(ObserveArgs),
}

/// `--cmd` 1 件分の生表現 (`@tick` は省略可)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CmdSpec {
    pub tick: Option<u64>,
    pub line: String,
}

/// 開始 tick と範囲の検証を終え、適用順に並んだコマンド。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledCmd {
    pub tick: u64,
    pub line: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunArgs {
    pub assets: Option<PathBuf>,
    pub seed: Option<u64>,
    pub ticks: u64,
    pub cmds: Vec<CmdSpec>,
    pub checksum_every: Option<u64>,
    pub replay_out: Option<PathBuf>,
    pub strict: bool,
    pub json: bool,
    /// `--dump-units`: 出力の `end` にユニット一覧を足す。
    pub dump_units: bool,
    /// `--dump-battles`: 出力の `end` に進行中の戦闘の一覧を足す。
    pub dump_battles: bool,
    /// `--dump-realms`: 出力の `end` に Realm ごとの資源・支配地・支配率を足す。
    pub dump_realms: bool,
    /// `--load <file>`: 開始前にセーブデータ (`WorldSave` JSON) を復元する。開始 tick はセーブの tick。
    pub load: Option<PathBuf>,
    /// `--save-out <file>`: 終了時の状態をセーブデータとして保存する。
    pub save_out: Option<PathBuf>,
    /// `--ai-all`: 開始 tick に全 Realm を AI 担当にする (`SetRealmAi` としてリプレイに記録)。
    pub ai_all: bool,
    /// `--player <TAG>`: 開始 tick に、その陣営 (最上位が同じ Realm) 以外を AI 担当にする。
    pub player: Option<String>,
    /// `--dump-ai <file>` (M4b-1): AI の日ごとの判断を JSON Lines で書き出す。
    pub dump_ai: Option<PathBuf>,
    /// `--diagnostics <file>` (M5a): スクリプトの診断 (`on_actions` の発火・効果の失敗) を JSON Lines で書き出す。
    pub diagnostics: Option<PathBuf>,
    /// `--eval "[@TAG:] <式>"` (M4b-1): 終了時に式を評価して `end.evals` に出す (複数可)。
    pub evals: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayArgs {
    pub assets: Option<PathBuf>,
    pub replay: PathBuf,
    pub json: bool,
}

/// `observe` (M4c-1): 複数シードの AI 対 AI の勝率集計。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObserveArgs {
    pub assets: Option<PathBuf>,
    /// `--seeds <a>..<b>` (両端を含む) または `--seeds <n>` (1 局だけ)。
    pub seed_from: u64,
    pub seed_to: u64,
    /// `--days <n>`: 1 局の最大日数。
    pub days: Option<u64>,
    pub json: bool,
    /// `--timing`: 実行時間 (`ms/year`) を出す (決定論の対象外)。
    pub timing: bool,
    /// M4c-2: `--jobs <n>`。
    pub jobs: usize,
    /// M4c-2: `--timeline <日>`。
    pub timeline: Option<u64>,
    /// M4c-2: `--max-win-share` / `--max-undecided` / `--max-errors`。
    pub max_win_share: Option<u64>,
    pub max_undecided: Option<u64>,
    pub max_errors: Option<u64>,
    /// M5a: `--diagnostics <file>`。各局のスクリプトの診断を `seed` 付きの JSON Lines で書き出す。
    pub diagnostics: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidateArgs {
    pub assets: Option<PathBuf>,
    pub json: bool,
}

pub fn usage_text(target: HelpTarget) -> &'static str {
    match target {
        HelpTarget::General => {
            "使い方 / Usage:\n\
             \x20 gsg-cli run [--assets <dir>] [--seed <u64>] --ticks <N>\n\
             \x20             [--cmd \"@<tick> <コンソール行>\"]...\n\
             \x20             [--checksum-every <K>] [--replay-out <file>] [--strict] [--json]\n\
             \x20             [--dump-units] [--dump-battles] [--dump-realms]\n\
             \x20             [--load <file>] [--save-out <file>]\n\
             \x20             [--ai-all | --player <TAG>] [--dump-ai <file>] [--diagnostics <file>]\n\
             \x20             [--eval <式>]...\n\
             \x20 gsg-cli replay [--assets <dir>] --replay <file> [--json]\n\
             \x20 gsg-cli validate [--assets <dir>] [--json]\n\
             \x20 gsg-cli observe [--assets <dir>] --seeds <a>..<b> [--days <n> | --years <n>]\n\
             \x20                [--jobs <n>] [--timeline <日>] [--max-win-share <‰>]\n\
             \x20                [--max-undecided <‰>] [--max-errors <n>] [--diagnostics <file>]\n\
             \x20                [--json] [--timing]"
        }
        HelpTarget::Run => {
            "使い方 / Usage:\n\
             \x20 gsg-cli run [--assets <dir>] [--seed <u64>] --ticks <N>\n\
             \x20             [--cmd \"@<tick> <コンソール行>\"]...\n\
             \x20             [--checksum-every <K>] [--replay-out <file>] [--strict] [--json]\n\
             \x20             [--dump-units] [--dump-battles] [--dump-realms]\n\
             \x20             [--load <file>] [--save-out <file>]\n\
             \x20             [--ai-all | --player <TAG>] [--dump-ai <file>] [--diagnostics <file>]\n\
             \x20             [--eval <式>]...\n\n\
             オプション:\n\
             \x20 --assets <dir>        アセットディレクトリ (既定: assets/ 自動探索)\n\
             \x20 --seed <u64>          PRNG シードを上書き (既定: scenario.json の seed)\n\
             \x20 --ticks <N>           進めるティック数 (必須)\n\
             \x20 --cmd <spec>          実行コマンド (`@<tick> <行>`。`@tick` 省略時は開始 tick)\n\
             \x20 --checksum-every <K>  K ティックごと (と最終 tick) の state_hash を出力\n\
             \x20 --replay-out <file>   リプレイログ JSON を保存 (--load 時の start_tick はセーブの tick)\n\
             \x20 --strict              コマンド拒否時に即終了 (終了コード 2)\n\
             \x20 --json                JSON 形式で出力\n\
             \x20 --dump-units          終了時のユニット一覧 (id / owner / location / moving_to / strength) を出力\n\
             \x20 --dump-battles        終了時に進行中の戦闘 (id / province / attackers / defenders / start_tick) を出力\n\
             \x20 --dump-realms         終了時の Realm ごとの資源・日収・支配地・陣営の支配率・ユニット数を出力\n\
             \x20 --load <file>         開始前にセーブデータを復元 (開始 tick はセーブの tick。\n\
             \x20                       PRNG もセーブから復元するので --seed とは併用不可)\n\
             \x20 --save-out <file>     終了時の状態をセーブデータ JSON に保存\n\
             \x20 --ai-all              開始 tick に全 Realm を AI 担当にする (SetRealmAi として記録)\n\
             \x20 --player <TAG>        開始 tick に TAG の陣営以外の Realm を AI 担当にする\n\
             \x20 --dump-ai <file>      AI の日ごとの判断 (宣戦の比較・編成・部隊運用) を JSON Lines で保存\n\
             \x20 --diagnostics <file> スクリプトの診断 (on_actions の発火・効果の失敗) を JSON Lines で保存\n\
             \x20 --eval <式>           終了時に式を評価して出力 (`[@TAG:] <式>`。複数可。M4b-1 の変数と式)"
        }
        HelpTarget::Replay => {
            "使い方 / Usage:\n\
             \x20 gsg-cli replay [--assets <dir>] --replay <file> [--json]\n\n\
             オプション:\n\
             \x20 --assets <dir>   アセットディレクトリ (既定: assets/ 自動探索)\n\
             \x20 --replay <file>  再生・検証するリプレイログ JSON (必須)\n\
             \x20 --json           JSON 形式で出力"
        }
        HelpTarget::Observe => {
            "使い方 / Usage:\n\
             \x20 gsg-cli observe [--assets <dir>] --seeds <a>..<b> [--days <n> | --years <n>]\n\
             \x20                [--jobs <n>] [--timeline <日>] [--max-win-share <‰>]\n\
             \x20                [--max-undecided <‰>] [--max-errors <n>] [--diagnostics <file>]\n\
             \x20                [--json] [--timing]\n\n\
             複数シードで全陣営を AI 担当にして対局させ、勝者・終局理由・決着日数・陣営ごとの生存と\n\
             最大支配数・戦争の一覧を集計する (M4c-1)。各局は決着した日で止める。\n\
             M4c-2 で長期の観測 (`--years 100`)・並列実行・勢力の推移・バランスの基準を足した。\n\n\
             オプション:\n\
             \x20 --assets <dir>    アセットディレクトリ (既定: assets/ 自動探索)\n\
             \x20 --seeds <a>..<b>  シードの範囲 (両端を含む。`--seeds 7` は 1 局だけ。必須)\n\
             \x20 --days <n>        1 局の最大日数 (既定: rules.max_days + 1、無ければ 3650)\n\
             \x20 --years <n>       1 局の最大年数 (365 日 × n。--days と同時には使えない)\n\
             \x20 --jobs <n>        n 局を並列に走らせる (結果は変わらない。上限 64)\n\
             \x20 --timeline <日>   陣営ごとの陸地の数をこの間隔で記録する\n\
             \x20 --max-win-share <‰>  1 陣営の勝ちの割合の上限 (千分率。超えたら終了コード 4)\n\
             \x20 --max-undecided <‰>  時間切れ・未決着の局の割合の上限 (千分率)\n\
             \x20 --max-errors <n>     効果の失敗と AI のコマンドの失敗の合計の上限\n\
             \x20 --diagnostics <file> 各局のスクリプトの診断 (on_actions の発火・効果の失敗) を\n\
             \x20                      seed 付きの JSON Lines で保存\n\
             \x20 --json            JSON 形式で出力 (同じシード群ならバイト単位で一致)\n\
             \x20 --timing          実行時間と ms/year を出す (決定論の対象外)"
        }
        HelpTarget::Validate => {
            "使い方 / Usage:\n\
             \x20 gsg-cli validate [--assets <dir>] [--json]\n\n\
             オプション:\n\
             \x20 --assets <dir>  アセットディレクトリ (既定: assets/ 自動探索)\n\
             \x20 --json          JSON 形式で出力"
        }
    }
}

/// CLI 引数 (`argv[1..]`) をパースする。
pub fn parse_cli(args: &[String]) -> Result<CliCommand, String> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(format!(
            "サブコマンドを指定してください (`run` / `replay` / `validate` / `observe`)\n\n{}",
            usage_text(HelpTarget::General)
        ));
    };

    match sub.as_str() {
        "-h" | "--help" | "help" => Ok(CliCommand::Help(HelpTarget::General)),
        "run" => parse_run_args(rest),
        "replay" => parse_replay_args(rest),
        "validate" => parse_validate_args(rest),
        "observe" => parse_observe_args(rest),
        other => Err(format!(
            "不明なサブコマンドです: `{other}` (`run` / `replay` / `validate` / `observe` を指定してください)"
        )),
    }
}

/// `--flag value` と `--flag=value` の両方を受け付ける値取り出し補助。
fn take_flag_value<'a>(
    arg: &'a str,
    flag: &str,
    rest: &mut std::slice::Iter<'a, String>,
) -> Result<Option<&'a str>, String> {
    if arg == flag {
        let val = rest
            .next()
            .ok_or_else(|| format!("オプション `{flag}` の値がありません"))?;
        return Ok(Some(val.as_str()));
    }
    if let Some(eq_rest) = arg.strip_prefix(flag).and_then(|s| s.strip_prefix('=')) {
        return Ok(Some(eq_rest));
    }
    Ok(None)
}

fn parse_u64_opt(flag: &str, value: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|_| format!("オプション `{flag}` の値が不正な非負整数です: `{value}`"))
}

fn parse_run_args(args: &[String]) -> Result<CliCommand, String> {
    let mut assets: Option<PathBuf> = None;
    let mut seed: Option<u64> = None;
    let mut ticks: Option<u64> = None;
    let mut cmds: Vec<CmdSpec> = Vec::new();
    let mut checksum_every: Option<u64> = None;
    let mut replay_out: Option<PathBuf> = None;
    let mut strict = false;
    let mut json = false;
    let mut dump_units = false;
    let mut dump_battles = false;
    let mut dump_realms = false;
    let mut load: Option<PathBuf> = None;
    let mut save_out: Option<PathBuf> = None;
    let mut ai_all = false;
    let mut player: Option<String> = None;
    let mut dump_ai: Option<PathBuf> = None;
    let mut diagnostics: Option<PathBuf> = None;
    let mut evals: Vec<String> = Vec::new();

    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let s = arg.as_str();
        if s == "-h" || s == "--help" {
            return Ok(CliCommand::Help(HelpTarget::Run));
        } else if s == "--dump-units" {
            dump_units = true;
        } else if s == "--dump-battles" {
            dump_battles = true;
        } else if s == "--dump-realms" {
            dump_realms = true;
        } else if s == "--strict" {
            strict = true;
        } else if s == "--ai-all" {
            ai_all = true;
        } else if s == "--json" {
            json = true;
        } else if let Some(val) = take_flag_value(s, "--assets", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--assets` に空のパスは指定できません".to_string());
            }
            assets = Some(PathBuf::from(val));
        } else if let Some(val) = take_flag_value(s, "--seed", &mut it)? {
            seed = Some(parse_u64_opt("--seed", val)?);
        } else if let Some(val) = take_flag_value(s, "--ticks", &mut it)? {
            ticks = Some(parse_u64_opt("--ticks", val)?);
        } else if let Some(val) = take_flag_value(s, "--cmd", &mut it)? {
            cmds.push(parse_cmd_spec(val)?);
        } else if let Some(val) = take_flag_value(s, "--checksum-every", &mut it)? {
            let k = parse_u64_opt("--checksum-every", val)?;
            if k == 0 {
                return Err("オプション `--checksum-every` には 1 以上を指定してください".to_string());
            }
            checksum_every = Some(k);
        } else if let Some(val) = take_flag_value(s, "--replay-out", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--replay-out` に空のパスは指定できません".to_string());
            }
            replay_out = Some(PathBuf::from(val));
        } else if let Some(val) = take_flag_value(s, "--load", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--load` に空のパスは指定できません".to_string());
            }
            load = Some(PathBuf::from(val));
        } else if let Some(val) = take_flag_value(s, "--save-out", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--save-out` に空のパスは指定できません".to_string());
            }
            save_out = Some(PathBuf::from(val));
        } else if let Some(val) = take_flag_value(s, "--eval", &mut it)? {
            if val.trim().is_empty() {
                return Err("オプション `--eval` に空の式は指定できません".to_string());
            }
            evals.push(val.trim().to_string());
        } else if let Some(val) = take_flag_value(s, "--dump-ai", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--dump-ai` に空のパスは指定できません".to_string());
            }
            dump_ai = Some(PathBuf::from(val));
        } else if let Some(val) = take_flag_value(s, "--diagnostics", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--diagnostics` に空のパスは指定できません".to_string());
            }
            diagnostics = Some(PathBuf::from(val));
        } else if let Some(val) = take_flag_value(s, "--player", &mut it)? {
            if val.trim().is_empty() {
                return Err("オプション `--player` に空のタグは指定できません".to_string());
            }
            player = Some(val.trim().to_string());
        } else {
            return Err(format!("`run` の不明なオプションまたは引数です: `{s}`"));
        }
    }

    let ticks = ticks.ok_or_else(|| "`run` には `--ticks <N>` が必須です".to_string())?;
    if load.is_some() && seed.is_some() {
        return Err(
            "`--load` と `--seed` は同時に指定できません (PRNG の状態はセーブデータから復元されます)"
                .to_string(),
        );
    }
    if ai_all && player.is_some() {
        return Err("`--ai-all` と `--player` は同時に指定できません".to_string());
    }
    Ok(CliCommand::Run(RunArgs {
        assets,
        seed,
        ticks,
        cmds,
        checksum_every,
        replay_out,
        strict,
        json,
        dump_units,
        dump_battles,
        dump_realms,
        load,
        save_out,
        ai_all,
        player,
        dump_ai,
        diagnostics,
        evals,
    }))
}

fn parse_replay_args(args: &[String]) -> Result<CliCommand, String> {
    let mut assets: Option<PathBuf> = None;
    let mut replay: Option<PathBuf> = None;
    let mut json = false;

    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let s = arg.as_str();
        if s == "-h" || s == "--help" {
            return Ok(CliCommand::Help(HelpTarget::Replay));
        } else if s == "--json" {
            json = true;
        } else if let Some(val) = take_flag_value(s, "--assets", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--assets` に空のパスは指定できません".to_string());
            }
            assets = Some(PathBuf::from(val));
        } else if let Some(val) = take_flag_value(s, "--replay", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--replay` に空のパスは指定できません".to_string());
            }
            replay = Some(PathBuf::from(val));
        } else {
            return Err(format!("`replay` の不明なオプションまたは引数です: `{s}`"));
        }
    }

    let replay = replay.ok_or_else(|| "`replay` には `--replay <file>` が必須です".to_string())?;
    Ok(CliCommand::Replay(ReplayArgs {
        assets,
        replay,
        json,
    }))
}

fn parse_validate_args(args: &[String]) -> Result<CliCommand, String> {
    let mut assets: Option<PathBuf> = None;
    let mut json = false;

    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let s = arg.as_str();
        if s == "-h" || s == "--help" {
            return Ok(CliCommand::Help(HelpTarget::Validate));
        } else if s == "--json" {
            json = true;
        } else if let Some(val) = take_flag_value(s, "--assets", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--assets` に空のパスは指定できません".to_string());
            }
            assets = Some(PathBuf::from(val));
        } else {
            return Err(format!("`validate` の不明なオプションまたは引数です: `{s}`"));
        }
    }

    Ok(CliCommand::Validate(ValidateArgs { assets, json }))
}

fn parse_observe_args(args: &[String]) -> Result<CliCommand, String> {
    let mut assets: Option<PathBuf> = None;
    let mut seeds: Option<(u64, u64)> = None;
    let mut days: Option<u64> = None;
    let mut json = false;
    let mut timing = false;
    let mut years: Option<u64> = None;
    let mut jobs = 1usize;
    let mut timeline: Option<u64> = None;
    let (mut max_win_share, mut max_undecided, mut max_errors) = (None, None, None);
    let mut diagnostics: Option<PathBuf> = None;

    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let s = arg.as_str();
        if s == "-h" || s == "--help" {
            return Ok(CliCommand::Help(HelpTarget::Observe));
        } else if let Some(val) = take_flag_value(s, "--years", &mut it)? {
            let y = parse_u64_opt("--years", val)?;
            if y == 0 || y > 1000 {
                return Err("オプション `--years` には 1〜1000 を指定してください".to_string());
            }
            years = Some(y);
        } else if let Some(val) = take_flag_value(s, "--jobs", &mut it)? {
            let n = parse_u64_opt("--jobs", val)?;
            if n == 0 || n > 64 {
                return Err("オプション `--jobs` には 1〜64 を指定してください".to_string());
            }
            jobs = n as usize;
        } else if let Some(val) = take_flag_value(s, "--timeline", &mut it)? {
            let n = parse_u64_opt("--timeline", val)?;
            if n == 0 {
                return Err("オプション `--timeline` には 1 以上を指定してください".to_string());
            }
            timeline = Some(n);
        } else if let Some(val) = take_flag_value(s, "--max-win-share", &mut it)? {
            max_win_share = Some(parse_permille("--max-win-share", val)?);
        } else if let Some(val) = take_flag_value(s, "--max-undecided", &mut it)? {
            max_undecided = Some(parse_permille("--max-undecided", val)?);
        } else if let Some(val) = take_flag_value(s, "--max-errors", &mut it)? {
            max_errors = Some(parse_u64_opt("--max-errors", val)?);
        } else if let Some(val) = take_flag_value(s, "--diagnostics", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--diagnostics` に空のパスは指定できません".to_string());
            }
            diagnostics = Some(PathBuf::from(val));
        } else if s == "--json" {
            json = true;
        } else if s == "--timing" {
            timing = true;
        } else if let Some(val) = take_flag_value(s, "--assets", &mut it)? {
            if val.is_empty() {
                return Err("オプション `--assets` に空のパスは指定できません".to_string());
            }
            assets = Some(PathBuf::from(val));
        } else if let Some(val) = take_flag_value(s, "--seeds", &mut it)? {
            seeds = Some(parse_seed_range(val)?);
        } else if let Some(val) = take_flag_value(s, "--days", &mut it)? {
            let d = parse_u64_opt("--days", val)?;
            if d == 0 {
                return Err("オプション `--days` には 1 以上を指定してください".to_string());
            }
            days = Some(d);
        } else {
            return Err(format!("`observe` の不明なオプションまたは引数です: `{s}`"));
        }
    }
    let (seed_from, seed_to) =
        seeds.ok_or_else(|| "`observe` には `--seeds <a>..<b>` が必要です".to_string())?;
    if let Some(y) = years {
        if days.is_some() {
            return Err("`--days` と `--years` は同時に指定できません".to_string());
        }
        days = Some(y * 365);
    }
    Ok(CliCommand::Observe(ObserveArgs {
        assets,
        seed_from,
        seed_to,
        days,
        json,
        timing,
        jobs,
        timeline,
        max_win_share,
        max_undecided,
        max_errors,
        diagnostics,
    }))
}

/// 千分率 (0〜1000)。
fn parse_permille(flag: &str, raw: &str) -> Result<u64, String> {
    let v = parse_u64_opt(flag, raw)?;
    if v > 1000 {
        return Err(format!("オプション `{flag}` には 0〜1000 (千分率) を指定してください"));
    }
    Ok(v)
}

/// `<a>..<b>` (両端を含む) または `<n>`。
pub(crate) fn parse_seed_range(raw: &str) -> Result<(u64, u64), String> {
    let (a, b) = match raw.split_once("..") {
        Some((a, b)) => (
            parse_u64_opt("--seeds", a.trim())?,
            parse_u64_opt("--seeds", b.trim_start_matches('=').trim())?,
        ),
        None => {
            let n = parse_u64_opt("--seeds", raw.trim())?;
            (n, n)
        }
    };
    if a > b {
        return Err(format!("`--seeds {raw}` の範囲が逆です (小さい方を先に書いてください)"));
    }
    Ok((a, b))
}

/// `--cmd` の 1 引数 (`"@<tick> <コンソール行>"` または `"<コンソール行>"`) を解析する。
pub fn parse_cmd_spec(raw: &str) -> Result<CmdSpec, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("`--cmd` に空のコマンドは指定できません".to_string());
    }
    if let Some(after_at) = trimmed.strip_prefix('@') {
        let Some((tick_str, rest)) = after_at.split_once(char::is_whitespace) else {
            return if after_at.is_empty() {
                Err("`--cmd` の `@` の後に tick とコマンド行を指定してください".to_string())
            } else if after_at.parse::<u64>().is_ok() {
                Err(format!(
                    "`--cmd \"{raw}\"` の `@{after_at}` の後にコンソール行がありません"
                ))
            } else {
                Err(format!(
                    "`--cmd \"{raw}\"` の tick 指定 `@{after_at}` が不正です (`@<tick> <行>` 形式で指定してください)"
                ))
            };
        };
        if tick_str.is_empty() {
            return Err(format!(
                "`--cmd \"{raw}\"` の `@` の後に tick がありません"
            ));
        }
        let tick = tick_str.parse::<u64>().map_err(|_| {
            format!("`--cmd \"{raw}\"` の tick 指定 `@{tick_str}` が不正な非負整数です")
        })?;
        let line = rest.trim().to_string();
        if line.is_empty() {
            return Err(format!(
                "`--cmd \"{raw}\"` の `@{tick_str}` の後にコンソール行がありません"
            ));
        }
        Ok(CmdSpec {
            tick: Some(tick),
            line,
        })
    } else {
        Ok(CmdSpec {
            tick: None,
            line: trimmed.to_string(),
        })
    }
}

/// 省略された tick を `start_tick` で補い、`[start_tick, start_tick + ticks]` の範囲を検証した上で
/// `(tick, 指定順)` で安定ソートする。
pub fn resolve_cmds(
    specs: &[CmdSpec],
    start_tick: u64,
    ticks: u64,
) -> Result<Vec<ScheduledCmd>, String> {
    let end_tick = start_tick
        .checked_add(ticks)
        .ok_or_else(|| format!("tick 範囲が u64 上限を超えています ({start_tick} + {ticks})"))?;

    let mut out = Vec::with_capacity(specs.len());
    for (idx, spec) in specs.iter().enumerate() {
        let tick = spec.tick.unwrap_or(start_tick);
        if tick < start_tick || tick > end_tick {
            return Err(format!(
                "--cmd #{} (`{}`) の tick {tick} が実行範囲 [{start_tick}, {end_tick}] の外です",
                idx + 1,
                spec.line
            ));
        }
        out.push(ScheduledCmd {
            tick,
            line: spec.line.clone(),
        });
    }
    // Rust 標準の sort_by_key は安定ソートなので、同 tick 内の指定順が保たれる。
    out.sort_by_key(|c| c.tick);
    Ok(out)
}

/// アセットディレクトリとして妥当か (`gsg-app` と同じ判定)。
fn looks_like_assets_dir(dir: &Path) -> bool {
    let data = dir.join("data");
    data.join("realms.json").is_file() || data.join("countries.json").is_file()
}

/// アセットディレクトリを探索する (`gsg-app` と同一の解決規則)。
///
/// 優先順: CLI `--assets` → `<cwd>/assets/prototype` → `<cwd>/assets` →
/// `<cwd>/../../assets/prototype` → `<cwd>/../../assets`
/// → 実行ファイルの祖先ディレクトリの `assets/prototype` → `assets`。
pub fn find_assets_dir(
    cli: Option<&Path>,
    cwd: &Path,
    exe: Option<&Path>,
) -> Result<PathBuf, String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn svec(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_run_and_replay_options() {
        let cmd = parse_cli(&svec(&[
            "run",
            "--assets",
            "custom_assets",
            "--seed=42",
            "--ticks",
            "48",
            "--cmd",
            "setowner 6 EJP",
            "--cmd=@24 annex WJP EJP",
            "--checksum-every",
            "24",
            "--replay-out",
            "out.json",
            "--strict",
            "--json",
            "--save-out=end.json",
        ]))
        .unwrap();

        assert_eq!(
            cmd,
            CliCommand::Run(RunArgs {
                assets: Some(PathBuf::from("custom_assets")),
                seed: Some(42),
                ticks: 48,
                cmds: vec![
                    CmdSpec {
                        tick: None,
                        line: "setowner 6 EJP".into(),
                    },
                    CmdSpec {
                        tick: Some(24),
                        line: "annex WJP EJP".into(),
                    },
                ],
                checksum_every: Some(24),
                replay_out: Some(PathBuf::from("out.json")),
                strict: true,
                json: true,
                dump_units: false,
                dump_battles: false,
                dump_realms: false,
                load: None,
                save_out: Some(PathBuf::from("end.json")),
                ai_all: false,
                player: None,
                dump_ai: None,
                diagnostics: None,
                evals: Vec::new(),
            })
        );

        let ai = parse_cli(&svec(&["run", "--ticks", "1", "--ai-all"])).unwrap();
        let CliCommand::Run(ai) = ai else {
            panic!("run になるはず");
        };
        assert!(ai.ai_all && ai.player.is_none());
        let player = parse_cli(&svec(&["run", "--ticks", "1", "--player=ejp"])).unwrap();
        let CliCommand::Run(player) = player else {
            panic!("run になるはず");
        };
        assert_eq!((player.ai_all, player.player.as_deref()), (false, Some("ejp")));
        let both = parse_cli(&svec(&["run", "--ticks", "1", "--ai-all", "--player", "EJP"]));
        assert!(both.unwrap_err().contains("同時に指定できません"));
        assert!(parse_cli(&svec(&["run", "--ticks", "1", "--player"])).is_err());

        let loaded = parse_cli(&svec(&["run", "--load", "s.json", "--ticks", "5"])).unwrap();
        let CliCommand::Run(loaded) = loaded else {
            panic!("run になるはず");
        };
        assert_eq!(loaded.load, Some(PathBuf::from("s.json")));
        assert_eq!((loaded.seed, loaded.save_out), (None, None));
        assert!(!loaded.dump_realms);

        let dumps = parse_cli(&svec(&["run", "--ticks", "1", "--dump-realms", "--dump-units"])).unwrap();
        let CliCommand::Run(dumps) = dumps else {
            panic!("run になるはず");
        };
        assert!(dumps.dump_realms && dumps.dump_units && !dumps.dump_battles);
        assert!(usage_text(HelpTarget::Run).contains("--dump-realms"));

        let replay = parse_cli(&svec(&[
            "replay",
            "--assets=my_assets",
            "--replay",
            "log.json",
            "--json",
        ]))
        .unwrap();
        assert_eq!(
            replay,
            CliCommand::Replay(ReplayArgs {
                assets: Some(PathBuf::from("my_assets")),
                replay: PathBuf::from("log.json"),
                json: true,
            })
        );

        let validate = parse_cli(&svec(&["validate", "--assets=custom_assets", "--json"])).unwrap();
        assert_eq!(
            validate,
            CliCommand::Validate(ValidateArgs {
                assets: Some(PathBuf::from("custom_assets")),
                json: true,
            })
        );
        assert_eq!(
            parse_cli(&svec(&["validate"])).unwrap(),
            CliCommand::Validate(ValidateArgs {
                assets: None,
                json: false,
            })
        );
        assert_eq!(
            parse_cli(&svec(&["validate", "--help"])).unwrap(),
            CliCommand::Help(HelpTarget::Validate)
        );
    }

    #[test]
    fn cmd_spec_handles_omitted_tick_and_rejects_bad_ticks() {
        assert_eq!(
            parse_cmd_spec("  setowner 6 EJP  ").unwrap(),
            CmdSpec {
                tick: None,
                line: "setowner 6 EJP".into(),
            }
        );
        assert_eq!(
            parse_cmd_spec("@0   setowner 6 EJP").unwrap(),
            CmdSpec {
                tick: Some(0),
                line: "setowner 6 EJP".into(),
            }
        );

        for bad in ["", "   ", "@", "@10", "@10   ", "@abc setowner 6 EJP", "@-1 setowner 6 EJP", "@ setowner 6 EJP"] {
            assert!(parse_cmd_spec(bad).is_err(), "`{bad}` はエラーになるべき");
        }
    }

    #[test]
    fn resolve_cmds_validates_range_and_sorts_stably_by_tick_and_order() {
        let specs = vec![
            parse_cmd_spec("@24 third_tick_first").unwrap(),
            parse_cmd_spec("omitted_first").unwrap(),
            parse_cmd_spec("@24 third_tick_second").unwrap(),
            parse_cmd_spec("@10 middle").unwrap(),
            parse_cmd_spec("@10 second_at_ten").unwrap(),
            parse_cmd_spec("omitted_second").unwrap(),
        ];

        // start_tick = 10, ticks = 20 => 範囲は [10, 30]
        let sorted = resolve_cmds(&specs, 10, 20).unwrap();
        let expected = vec![
            ScheduledCmd { tick: 10, line: "omitted_first".into() },
            ScheduledCmd { tick: 10, line: "middle".into() },
            ScheduledCmd { tick: 10, line: "second_at_ten".into() },
            ScheduledCmd { tick: 10, line: "omitted_second".into() },
            ScheduledCmd { tick: 24, line: "third_tick_first".into() },
            ScheduledCmd { tick: 24, line: "third_tick_second".into() },
        ];
        assert_eq!(sorted, expected);

        // 範囲外 (start_tick 未満、および end_tick 超過)
        let too_early = vec![parse_cmd_spec("@9 setowner 1 EJP").unwrap()];
        assert!(resolve_cmds(&too_early, 10, 20).is_err());

        let too_late = vec![parse_cmd_spec("@31 setowner 1 EJP").unwrap()];
        assert!(resolve_cmds(&too_late, 10, 20).is_err());

        // end_tick ちょうど (T == start_tick + ticks) は許可される
        let at_end = vec![parse_cmd_spec("@30 setowner 1 EJP").unwrap()];
        assert_eq!(
            resolve_cmds(&at_end, 10, 20).unwrap(),
            vec![ScheduledCmd { tick: 30, line: "setowner 1 EJP".into() }]
        );
    }

    #[test]
    fn rejects_unknown_options_missing_required_and_bad_values() {
        for bad_args in [
            &["run"][..],                                      // --ticks 欠落
            &["run", "--ticks", "10", "--unknown"][..],        // 未知オプション
            &["run", "--ticks", "10", "extra_pos"][..],        // 余分な位置引数
            &["run", "--ticks", "abc"][..],                    // 不正な --ticks
            &["run", "--ticks", "10", "--seed", "-1"][..],     // 不正な --seed
            &["run", "--ticks", "10", "--checksum-every", "0"][..],
            &["run", "--ticks", "10", "--assets"][..],         // 値なし
            &["run", "--ticks", "10", "--cmd", "@abc x"][..],  // 不正な @tick
            &["run", "--ticks", "10", "--load"][..],           // 値なし
            &["run", "--ticks", "10", "--save-out="][..],      // 空のパス
            &["run", "--ticks", "10", "--load", "s.json", "--seed", "1"][..], // --load と --seed
            &["replay"][..],                                   // --replay 欠落
            &["replay", "--replay", "a.json", "--strict"][..], // replay に無いオプション
            &["unknown_sub"][..],
            &["validate", "--strict"][..],                    // validate に無いオプション
            &["validate", "--ticks", "10"][..],
            &["validate", "--assets"][..],                    // 値なし
            &[][..],
        ] {
            assert!(parse_cli(&svec(bad_args)).is_err(), "{bad_args:?}");
        }
    }

    #[test]
    fn finds_assets_dir_like_gsg_app() {
        struct TempDir(PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let guard = TempDir(
            std::env::temp_dir().join(format!("gsg_cli_assets_test_{}", std::process::id())),
        );
        let root = &guard.0;
        let _ = std::fs::remove_dir_all(root);
        let nested = root.join("crates").join("gsg-cli");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(root.join("assets").join("data")).unwrap();
        std::fs::write(root.join("assets").join("data").join("realms.json"), "[]").unwrap();

        let found = find_assets_dir(None, &nested, None).unwrap();
        assert_eq!(found, nested.join("..").join("..").join("assets"));

        std::fs::create_dir_all(root.join("assets").join("prototype").join("data")).unwrap();
        std::fs::write(root.join("assets").join("prototype").join("data").join("realms.json"), "[]").unwrap();
        assert_eq!(
            find_assets_dir(None, root, None).unwrap(),
            root.join("assets").join("prototype")
        );
        assert_eq!(
            find_assets_dir(None, &nested, None).unwrap(),
            nested.join("..").join("..").join("assets").join("prototype")
        );
        assert_eq!(
            find_assets_dir(Some(&root.join("assets")), root, None).unwrap(),
            root.join("assets")
        );

        let missing = root.join("nonexistent");
        assert!(find_assets_dir(Some(&missing), root, None).is_err());
    }
}

#[cfg(test)]
mod observe_args_tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn seed_range_accepts_range_and_single() {
        assert_eq!(parse_seed_range("1..30"), Ok((1, 30)));
        assert_eq!(parse_seed_range("7"), Ok((7, 7)));
        assert!(parse_seed_range("3..1").is_err());
        assert!(parse_seed_range("a..b").is_err());
    }

    #[test]
    fn observe_args_parse() {
        let c = parse_cli(&s(&["observe", "--seeds", "0..30", "--days", "100", "--json"])).unwrap();
        assert_eq!(
            c,
            CliCommand::Observe(ObserveArgs {
                assets: None,
                seed_from: 0,
                seed_to: 30,
                days: Some(100),
                json: true,
                timing: false,
                jobs: 1,
                timeline: None,
                max_win_share: None,
                max_undecided: None,
                max_errors: None,
                diagnostics: None,
            })
        );
        let c = parse_cli(&s(&[
            "observe", "--seeds", "0..3", "--years", "100", "--jobs", "4", "--timeline", "365",
            "--max-win-share", "600", "--max-undecided", "100", "--max-errors", "0",
        ]))
        .unwrap();
        let CliCommand::Observe(o) = c else { panic!("observe") };
        assert_eq!(o.days, Some(36_500));
        assert_eq!((o.jobs, o.timeline), (4, Some(365)));
        assert_eq!((o.max_win_share, o.max_undecided, o.max_errors), (Some(600), Some(100), Some(0)));
        for bad in [
            &["observe", "--seeds", "0", "--days", "10", "--years", "1"][..],
            &["observe", "--seeds", "0", "--jobs", "0"],
            &["observe", "--seeds", "0", "--max-win-share", "1001"],
            &["observe", "--seeds", "0", "--timeline", "0"],
        ] {
            assert!(parse_cli(&s(bad)).is_err(), "{bad:?}");
        }
        assert!(parse_cli(&s(&["observe"])).is_err());
        assert_eq!(parse_cli(&s(&["observe", "-h"])), Ok(CliCommand::Help(HelpTarget::Observe)));
    }
}
