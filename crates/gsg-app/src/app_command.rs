//! アプリ層コマンド (`AppCommand`) と、コンソールの 2 段パース。
//!
//! 表示・再生制御はシミュレーション状態ではないので `gsg-core` には置かない。
//! `map_mode` / `speed` / `paused` は `GsgApp` (`TickDriver` を含む) が保持し、
//! `SimCommand` のリプレイログにも State Checksum にも入らない。
//!
//! # 2 段パース
//! 1. [`parse_input`] はまず `AppCommand` (`pause` / `speed` / `tick` / `mapmode` / `reload`) と
//!    `help` / `clear` を解釈する。
//! 2. 一致しなかった入力だけを `gsg_core::parse_console_line` へ回し、`SimCommand` または
//!    問い合わせ `Query` として受け取る。
//!
//! Tab 補完候補は [`autocomplete_candidates`] が両パーサーの候補を結合して返す。

use std::fmt;

use gsg_core::{
    parse_console_line, ConsoleAction, MapMode, ParseError, Query, SimCommand, World,
    MAX_ADVANCE_TICKS,
};

use crate::ui::diplomacy_map::MapView;

pub const MIN_SPEED: u8 = 1;
pub const MAX_SPEED: u8 = 5;
pub const DEFAULT_SPEED: u8 = 3;

/// アプリ層で完結するコマンド。`Copy` なのでコンソールから値で受け渡せる。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AppCommand {
    SetMapMode(MapView),
    /// 明示的な一時停止 / 再生 (コンソールの `pause` は `TogglePause`。スクリプト・CLI 向けの正規形)。
    #[allow(dead_code)]
    SetPaused(bool),
    TogglePause,
    /// 速度 `1..=5`。
    SetSpeed(u8),
    /// `assets/` からの再読み込み (`World::reload_from_dir`)。
    ReloadData,
    /// `n` ティック進める (`World::step_n`)。一時停止中でも実行できる。
    Tick(u32),
    /// M4b-2: 記録中のリプレイを saves フォルダへ書き出す。
    SaveReplay,
    /// 表示モード (プレイヤー / 開発者) の切替。`F12` と開発者モードの上部バーから発行する
    /// (表示状態なので `World` には触れない。コンソールからは使わない)。
    ToggleDevMode,
}

/// コンソール 1 行のパース結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsoleInput {
    App(AppCommand),
    Help,
    Clear,
    Sim(SimCommand),
    Query(Query),
}

/// コンソール入力のパースエラー。コア側と共通のものは [`ParseError`] を包む。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsoleParseError {
    Core(ParseError),
    UnknownMapMode(String),
    InvalidSpeed(u8),
    TickCountTooLarge { requested: u32, max: u32 },
}

impl From<ParseError> for ConsoleParseError {
    fn from(e: ParseError) -> Self {
        Self::Core(e)
    }
}

impl fmt::Display for ConsoleParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Core(e) => write!(f, "{e}"),
            Self::UnknownMapMode(m) => write!(
                f,
                "マップモード `{m}` は存在しません (country / state / province / diplomacy)"
            ),
            Self::InvalidSpeed(s) => write!(
                f,
                "速度 {s} は範囲外です ({MIN_SPEED}..={MAX_SPEED})"
            ),
            Self::TickCountTooLarge { requested, max } => write!(
                f,
                "ティック数 {requested} が大きすぎます (最大 {max})"
            ),
        }
    }
}

impl std::error::Error for ConsoleParseError {}

/// アプリ側の正規コマンド名 (ソート済み)。
const APP_COMMAND_NAMES: &[&str] = &["clear", "help", "mapmode", "pause", "reload", "replay", "speed", "tick"];
const SPEED_NAMES: &[&str] = &["1", "2", "3", "4", "5"];
const MAP_MODE_NAMES: &[&str] = &["country", "state", "province", "diplomacy"];

fn canonical_app_command(name: &str) -> Option<&'static str> {
    match name {
        "help" | "?" => Some("help"),
        "clear" | "cls" => Some("clear"),
        "mapmode" | "map_mode" => Some("mapmode"),
        "reload" => Some("reload"),
        "replay" => Some("replay"),
        "pause" => Some("pause"),
        "speed" => Some("speed"),
        "tick" => Some("tick"),
        _ => None,
    }
}

fn expect_max(command: &str, args: &[&str], max: usize) -> Result<(), ParseError> {
    if args.len() > max {
        Err(ParseError::TooManyArguments {
            command: command.to_string(),
            extra: args.len() - max,
        })
    } else {
        Ok(())
    }
}

fn required<'a>(
    command: &str,
    args: &[&'a str],
    idx: usize,
    name: &'static str,
) -> Result<&'a str, ParseError> {
    args.get(idx)
        .copied()
        .ok_or_else(|| ParseError::MissingArgument {
            command: command.to_string(),
            argument: name,
        })
}

fn parse_u32(command: &str, argument: &'static str, value: &str) -> Result<u32, ParseError> {
    value.parse::<u32>().map_err(|_| ParseError::InvalidNumber {
        command: command.to_string(),
        argument,
        value: value.to_string(),
    })
}

/// 1 行をパースする (1 段目: app コマンド → 2 段目: コアのパーサー)。
pub fn parse_input(world: &World, input: &str) -> Result<ConsoleInput, ConsoleParseError> {
    let mut tokens = input.split_whitespace();
    let Some(head) = tokens.next() else {
        return Err(ParseError::Empty.into());
    };
    let Some(command) = canonical_app_command(&head.to_lowercase()) else {
        // 2 段目: コア側 (SimCommand / Query)。未知のコマンドはコアが UnknownCommand を返す。
        return Ok(match parse_console_line(world, input)? {
            ConsoleAction::Sim(cmd) => ConsoleInput::Sim(cmd),
            ConsoleAction::Query(q) => ConsoleInput::Query(q),
        });
    };
    let args: Vec<&str> = tokens.collect();

    match command {
        "help" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleInput::Help)
        }
        "clear" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleInput::Clear)
        }
        "mapmode" => {
            expect_max(command, &args, 1)?;
            let name = required(command, &args, 0, "mode")?;
            let mode = match name.to_lowercase().as_str() {
                "country" => MapMode::Country.into(),
                "state" => MapMode::State.into(),
                "province" => MapMode::Province.into(),
                "diplomacy" => MapView::Diplomacy,
                _ => return Err(ConsoleParseError::UnknownMapMode(name.to_string())),
            };
            Ok(ConsoleInput::App(AppCommand::SetMapMode(mode)))
        }
        "reload" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleInput::App(AppCommand::ReloadData))
        }
        "pause" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleInput::App(AppCommand::TogglePause))
        }
        "replay" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleInput::App(AppCommand::SaveReplay))
        }
        "speed" => {
            expect_max(command, &args, 1)?;
            let n = parse_u32(command, "speed", required(command, &args, 0, "speed")?)?;
            if !(u32::from(MIN_SPEED)..=u32::from(MAX_SPEED)).contains(&n) {
                return Err(ConsoleParseError::InvalidSpeed(n.min(u32::from(u8::MAX)) as u8));
            }
            Ok(ConsoleInput::App(AppCommand::SetSpeed(n as u8)))
        }
        "tick" => {
            expect_max(command, &args, 1)?;
            let n = parse_u32(command, "ticks", required(command, &args, 0, "ticks")?)?;
            if n > MAX_ADVANCE_TICKS {
                return Err(ConsoleParseError::TickCountTooLarge {
                    requested: n,
                    max: MAX_ADVANCE_TICKS,
                });
            }
            Ok(ConsoleInput::App(AppCommand::Tick(n)))
        }
        _ => unreachable!("canonical_app_command returned an unknown command: {command}"),
    }
}

/// アプリ側コマンドの補完候補 (入力全体を置き換える完成形)。
fn app_candidates(prefix: &str) -> Vec<String> {
    let text = prefix.trim_start();
    let ends_with_space = text.ends_with(char::is_whitespace);
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let (done, current): (&[&str], &str) = match tokens.split_last() {
        Some((last, rest)) if !ends_with_space => (rest, last),
        _ => (tokens.as_slice(), ""),
    };
    let current_lc = current.to_lowercase();

    if done.is_empty() {
        return APP_COMMAND_NAMES
            .iter()
            .filter(|n| n.starts_with(&current_lc))
            .map(|n| (*n).to_string())
            .collect();
    }
    let candidates: &[&str] = match (canonical_app_command(&done[0].to_lowercase()), done.len()) {
        (Some("mapmode"), 1) => MAP_MODE_NAMES,
        (Some("speed"), 1) => SPEED_NAMES,
        _ => return Vec::new(),
    };
    let base = format!("{} ", done.join(" "));
    let mut names: Vec<&str> = candidates
        .iter()
        .copied()
        .filter(|n| n.starts_with(&current_lc))
        .collect();
    names.sort_unstable();
    names.into_iter().map(|n| format!("{base}{n}")).collect()
}

/// Tab 補完候補。コア側パーサーとアプリ側パーサーの候補を結合する。
///
/// 第 1 トークンは全体をソートして重複を除く。引数位置ではどちらか一方しか候補を持たない。
pub fn autocomplete_candidates(world: &World, prefix: &str) -> Vec<String> {
    let mut out = gsg_core::autocomplete_candidates(world, prefix);
    out.extend(app_candidates(prefix));
    if !prefix.trim_start().contains(char::is_whitespace) {
        out.sort();
        out.dedup();
    }
    out
}

/// アプリ側コマンドのヘルプ。
const APP_HELP: &str = "表示・再生制御 / Display & playback:\n\
     \x20 help, ?                             このヘルプを表示 / show this help\n\
     \x20 clear, cls                          ログを消去 / clear the log\n\
     \x20 mapmode <country|state|province|diplomacy>\n\
     \x20                                     マップモードを切替 / switch map mode\n\
     \x20   (alias: map_mode)\n\
     \x20 reload                              assets を再読み込み / reload assets\n\
     \x20 replay                              記録中のリプレイを保存 / save the recorded replay\n\
     \x20 pause                               一時停止/再生を切替 / toggle pause\n\
     \x20 speed <1..5>                        ゲーム速度を変更 / set game speed\n\
     \x20 tick <N>                            N ティック進める / advance N ticks";

/// コンソール `help` の全文 (アプリ側 + コア側)。
pub fn help_text() -> String {
    format!("利用可能なコマンド / Available commands:\n{APP_HELP}\n\n{}", gsg_core::help_text())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gsg_core::{RealmId, ProvinceId, StateId};

    /// 3 国 (AAA / BBB / CCC)・2 ステート・3 プロヴィンスの最小ワールド。
    fn world() -> World {
        let mut w = World::empty([0, 0, 255]);
        for (i, tag) in ["AAA", "BBB", "CCC"].into_iter().enumerate() {
            let id = RealmId(i as u16 + 1);
            w.realms.push(gsg_core::Realm {
                id,
                tag: tag.into(),
                name: tag.into(),
                color: [1, 2, 3],
                parent: None,
            });
            w.tag_to_realm.insert(tag.into(), id);
        }
        for i in 1..=2u16 {
            w.states.push(gsg_core::State {
                id: StateId(i),
                name: format!("S{i}"),
                owner: RealmId(i),
                color: [9, 9, 9],
                provinces: vec![ProvinceId(i)],
            });
        }
        for i in 1..=3u16 {
            w.provinces.push(gsg_core::Province {
                id: ProvinceId(i),
                name: format!("P{i}"),
                rgb: [i as u8, 0, 0],
                kind: gsg_core::ProvinceKind::Land,
                state_id: Some(StateId(i.min(2))),
                controller: Some(RealmId(i.min(2))),
            });
        }
        w
    }

    #[test]
    fn app_commands_are_parsed_by_the_first_stage() {
        let w = world();
        let p = |l: &str| parse_input(&w, l).unwrap();
        assert_eq!(p("pause"), ConsoleInput::App(AppCommand::TogglePause));
        assert_eq!(p("PAUSE"), ConsoleInput::App(AppCommand::TogglePause));
        assert_eq!(p("speed 5"), ConsoleInput::App(AppCommand::SetSpeed(5)));
        assert_eq!(p("speed 1"), ConsoleInput::App(AppCommand::SetSpeed(1)));
        assert_eq!(p("tick 72"), ConsoleInput::App(AppCommand::Tick(72)));
        assert_eq!(p("tick 0"), ConsoleInput::App(AppCommand::Tick(0)));
        assert_eq!(
            p(&format!("tick {MAX_ADVANCE_TICKS}")),
            ConsoleInput::App(AppCommand::Tick(MAX_ADVANCE_TICKS))
        );
        assert_eq!(
            p("mapmode State"),
            ConsoleInput::App(AppCommand::SetMapMode(MapMode::State.into()))
        );
        assert_eq!(
            p("map_mode province"),
            ConsoleInput::App(AppCommand::SetMapMode(MapMode::Province.into()))
        );
        assert_eq!(p("reload"), ConsoleInput::App(AppCommand::ReloadData));
        assert_eq!(p("replay"), ConsoleInput::App(AppCommand::SaveReplay));
        assert_eq!(p("help"), ConsoleInput::Help);
        assert_eq!(p("?"), ConsoleInput::Help);
        assert_eq!(p("CLS"), ConsoleInput::Clear);
    }

    #[test]
    fn sim_commands_and_queries_fall_through_to_the_core_parser() {
        let w = world();
        let p = |l: &str| parse_input(&w, l).unwrap();
        assert_eq!(
            p("setowner 1 bbb"),
            ConsoleInput::Sim(SimCommand::SetOwner {
                state: StateId(1),
                realm: RealmId(2)
            })
        );
        assert_eq!(
            p("annex AAA CCC"),
            ConsoleInput::Sim(SimCommand::Annex {
                target: RealmId(1),
                by: RealmId(3)
            })
        );
        assert_eq!(p("path 1 3"), ConsoleInput::Query(Query::Path {
            from: ProvinceId(1),
            to: ProvinceId(3),
            same_owner: false
        }));
        assert_eq!(p("path clear"), ConsoleInput::Query(Query::PathClear));
        assert_eq!(p("info 2"), ConsoleInput::Query(Query::Info(Some(ProvinceId(2)))));
        assert_eq!(p("adj"), ConsoleInput::Query(Query::Adj(None)));
    }

    #[test]
    fn parse_errors_cover_both_stages() {
        let w = world();
        let err = |l: &str| parse_input(&w, l).unwrap_err();
        assert_eq!(err("  "), ConsoleParseError::Core(ParseError::Empty));
        assert!(matches!(
            err("foo"),
            ConsoleParseError::Core(ParseError::UnknownCommand { .. })
        ));
        assert_eq!(err("speed 0"), ConsoleParseError::InvalidSpeed(0));
        assert_eq!(err("speed 6"), ConsoleParseError::InvalidSpeed(6));
        assert_eq!(err("speed 9999"), ConsoleParseError::InvalidSpeed(255));
        assert!(matches!(err("speed"), ConsoleParseError::Core(ParseError::MissingArgument { .. })));
        assert!(matches!(err("speed x"), ConsoleParseError::Core(ParseError::InvalidNumber { .. })));
        assert!(matches!(err("speed -1"), ConsoleParseError::Core(ParseError::InvalidNumber { .. })));
        assert!(matches!(err("speed 1 2"), ConsoleParseError::Core(ParseError::TooManyArguments { .. })));
        assert!(matches!(err("tick"), ConsoleParseError::Core(ParseError::MissingArgument { .. })));
        assert!(matches!(err("tick -3"), ConsoleParseError::Core(ParseError::InvalidNumber { .. })));
        assert!(matches!(err("tick 1.5"), ConsoleParseError::Core(ParseError::InvalidNumber { .. })));
        assert_eq!(
            err(&format!("tick {}", MAX_ADVANCE_TICKS + 1)),
            ConsoleParseError::TickCountTooLarge {
                requested: MAX_ADVANCE_TICKS + 1,
                max: MAX_ADVANCE_TICKS
            }
        );
        assert!(matches!(err("pause now"), ConsoleParseError::Core(ParseError::TooManyArguments { .. })));
        assert!(matches!(err("reload x"), ConsoleParseError::Core(ParseError::TooManyArguments { .. })));
        assert!(matches!(err("help me"), ConsoleParseError::Core(ParseError::TooManyArguments { .. })));
        assert!(matches!(err("mapmode"), ConsoleParseError::Core(ParseError::MissingArgument { .. })));
        assert_eq!(
            err("mapmode terrain"),
            ConsoleParseError::UnknownMapMode("terrain".into())
        );
        // コア側のエラーもそのまま伝わる。
        assert_eq!(
            err("setowner 9 AAA"),
            ConsoleParseError::Core(ParseError::UnknownState(StateId(9)))
        );
        assert!(err("mapmode terrain").to_string().contains("terrain"));
    }

    #[test]
    fn autocomplete_merges_both_parsers() {
        let w = world();
        // 第 1 トークン: 両側の正規名をソートして結合 (エイリアスは出さない)。
        assert_eq!(
            autocomplete_candidates(&w, ""),
            vec![
                "adj", "ai", "ally", "annex", "battles", "buildings", "cancel_project", "choose", "clear", "coalition", "decide",
                "decisions", "disband", "eval", "hash", "help", "info", "leave_coalition", "mapmode",
                "move", "path", "pause", "peace", "projects", "propose", "propose_ally", "realms", "recruit", "reload",
                "replay", "respond", "respond_ally", "setcontroller", "setowner", "setparent", "setstrength",
                "setvar", "spawn", "speed", "start_project", "stop", "tick", "unally", "units",
                "war"
            ]
        );
        assert_eq!(
            autocomplete_candidates(&w, "s"),
            vec!["setcontroller", "setowner", "setparent", "setstrength", "setvar", "spawn", "speed", "start_project", "stop"]
        );
        assert_eq!(autocomplete_candidates(&w, "p"), vec!["path", "pause", "peace", "projects", "propose", "propose_ally"]);
        assert_eq!(autocomplete_candidates(&w, "a"), vec!["adj", "ai", "ally", "annex"]);
        assert_eq!(autocomplete_candidates(&w, "t"), vec!["tick"]);
        assert_eq!(autocomplete_candidates(&w, "m"), vec!["mapmode", "move"]);
        assert!(autocomplete_candidates(&w, "zzz").is_empty());
        // app 側の引数。
        assert_eq!(
            autocomplete_candidates(&w, "mapmode "),
            vec!["mapmode country", "mapmode diplomacy", "mapmode province", "mapmode state"]
        );
        assert_eq!(autocomplete_candidates(&w, "map_mode p"), vec!["map_mode province"]);
        assert_eq!(autocomplete_candidates(&w, "mapmode CO"), vec!["mapmode country"]);
        assert_eq!(
            autocomplete_candidates(&w, "speed "),
            vec!["speed 1", "speed 2", "speed 3", "speed 4", "speed 5"]
        );
        assert_eq!(autocomplete_candidates(&w, "speed 4"), vec!["speed 4"]);
        assert!(autocomplete_candidates(&w, "speed 7").is_empty());
        assert!(autocomplete_candidates(&w, "speed 4 ").is_empty());
        assert!(autocomplete_candidates(&w, "tick ").is_empty());
        assert!(autocomplete_candidates(&w, "pause ").is_empty());
        // コア側の引数 (ID は数値順を維持)。
        assert_eq!(
            autocomplete_candidates(&w, "setowner 1 b"),
            vec!["setowner 1 BBB"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "adj "),
            vec!["adj 1", "adj 2", "adj 3"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "path "),
            vec!["path clear", "path 1", "path 2", "path 3"]
        );
    }

    #[test]
    fn help_text_lists_app_and_core_commands() {
        let help = help_text();
        for cmd in [
            "help", "clear", "mapmode", "reload", "pause", "speed <1..5>", "tick <N>", "info",
            "setowner", "setcontroller", "annex", "adj", "path <from_id> <to_id> [same_owner]",
        ] {
            assert!(help.contains(cmd), "help に {cmd} がありません");
        }
        assert!(help.contains("map_mode") && help.contains("set_owner"));
    }
}
