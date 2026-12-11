//! コンソール入力のパーサ。
//!
//! 公開 API のシグネチャは固定。
//!
//! 対応コマンド(正規名 / エイリアス):
//! - `help` / `?`
//! - `clear` / `cls`
//! - `info [province_id]`
//! - `setowner <state_id> <country_tag>` / `set_owner`
//! - `setcontroller <province_id> <country_tag>` / `set_controller`
//! - `annex <target_tag> <by_tag>`
//! - `mapmode <country|state|province>` / `map_mode`
//! - `reload`
//!
//! コマンド名・国タグ・マップモード名は大文字小文字を区別しない。

use crate::command::Command;
use crate::types::{CountryId, MapMode, ParseError, ProvinceId, StateId};
use crate::world::World;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsoleAction {
    Command(crate::command::Command),
    Help,
    Info(Option<crate::types::ProvinceId>),
    Clear,
}

/// 正規コマンド名(ソート済み)。補完の第一候補・ヘルプ表示に使う。
const COMMAND_NAMES: &[&str] = &[
    "annex",
    "clear",
    "help",
    "info",
    "mapmode",
    "reload",
    "setcontroller",
    "setowner",
];

const MAP_MODE_NAMES: &[&str] = &["country", "state", "province"];

/// 入力されたコマンド名を正規名へ解決する(大文字小文字は無視)。
fn canonical_command(name: &str) -> Option<&'static str> {
    match name {
        "help" | "?" => Some("help"),
        "clear" | "cls" => Some("clear"),
        "info" => Some("info"),
        "setowner" | "set_owner" => Some("setowner"),
        "setcontroller" | "set_controller" => Some("setcontroller"),
        "annex" => Some("annex"),
        "mapmode" | "map_mode" => Some("mapmode"),
        "reload" => Some("reload"),
        _ => None,
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum ArgKind {
    StateId,
    ProvinceId,
    Country,
    MapMode,
}

/// 正規コマンドの `idx` 番目(0 始まり)の引数の種類。
fn arg_kind(command: &str, idx: usize) -> Option<ArgKind> {
    match (command, idx) {
        ("setowner", 0) => Some(ArgKind::StateId),
        ("setowner", 1) | ("setcontroller", 1) | ("annex", 0 | 1) => Some(ArgKind::Country),
        ("setcontroller", 0) | ("info", 0) => Some(ArgKind::ProvinceId),
        ("mapmode", 0) => Some(ArgKind::MapMode),
        _ => None,
    }
}

/// ヘルプ文字列。
pub fn help_text() -> &'static str {
    "利用可能なコマンド / Available commands:\n\
     \x20 help, ?                             このヘルプを表示 / show this help\n\
     \x20 clear, cls                          ログを消去 / clear the log\n\
     \x20 info [province_id]                 プロヴィンス情報を表示 / show province info\n\
     \x20 setowner <state_id> <TAG>          ステートの所有国を変更 / change state owner\n\
     \x20   (alias: set_owner)\n\
     \x20 setcontroller <province_id> <TAG>   プロヴィンスの占領国を変更 / change province controller\n\
     \x20   (alias: set_controller)\n\
     \x20 annex <TARGET_TAG> <BY_TAG>        国を併合 / annex a country\n\
     \x20 mapmode <country|state|province>   マップモードを切替 / switch map mode\n\
     \x20   (alias: map_mode)\n\
     \x20 reload                              assets を再読み込み / reload assets\n\
     \n\
     例 / Examples:\n\
     \x20 setowner 6 EJP\n\
     \x20 setcontroller 34 EJP\n\
     \x20 annex WJP EJP\n\
     \x20 mapmode state\n\
     \x20 reload"
}

fn parse_u16(command: &str, argument: &'static str, value: &str) -> Result<u16, ParseError> {
    value.parse::<u16>().map_err(|_| ParseError::InvalidNumber {
        command: command.to_string(),
        argument,
        value: value.to_string(),
    })
}

fn arg<'a>(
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

fn country_arg(
    world: &World,
    command: &str,
    args: &[&str],
    idx: usize,
    name: &'static str,
) -> Result<CountryId, ParseError> {
    let tag = arg(command, args, idx, name)?;
    world
        .country_by_tag(tag)
        .ok_or_else(|| ParseError::UnknownCountryTag(tag.to_string()))
}

/// 海域/未定義 ID (`0`) と存在しない ID を区別せず拒否する。
fn state_id_arg(command: &str, args: &[&str], world: &World) -> Result<StateId, ParseError> {
    let id = StateId(parse_u16(
        command,
        "state_id",
        arg(command, args, 0, "state_id")?,
    )?);
    if id.0 == 0 || world.state(id).is_none() {
        return Err(ParseError::UnknownState(id));
    }
    Ok(id)
}

fn province_id_arg(command: &str, args: &[&str], world: &World) -> Result<ProvinceId, ParseError> {
    let id = ProvinceId(parse_u16(
        command,
        "province_id",
        arg(command, args, 0, "province_id")?,
    )?);
    if id.0 == 0 || world.province(id).is_none() {
        return Err(ParseError::UnknownProvince(id));
    }
    Ok(id)
}

/// 1 行の入力をパースする。
pub fn parse_console_line(world: &World, input: &str) -> Result<ConsoleAction, ParseError> {
    let mut tokens = input.split_whitespace();
    let Some(head) = tokens.next() else {
        return Err(ParseError::Empty);
    };
    let command = canonical_command(&head.to_lowercase()).ok_or_else(|| {
        ParseError::UnknownCommand {
            command: head.to_string(),
        }
    })?;
    let args: Vec<&str> = tokens.collect();

    match command {
        "help" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleAction::Help)
        }
        "clear" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleAction::Clear)
        }
        "info" => {
            expect_max(command, &args, 1)?;
            match args.first() {
                None => Ok(ConsoleAction::Info(None)),
                Some(_) => {
                    let id = province_id_arg(command, &args, world)?;
                    Ok(ConsoleAction::Info(Some(id)))
                }
            }
        }
        "setowner" => {
            expect_max(command, &args, 2)?;
            let state = state_id_arg(command, &args, world)?;
            let country = country_arg(world, command, &args, 1, "country_tag")?;
            Ok(ConsoleAction::Command(Command::SetOwner { state, country }))
        }
        "setcontroller" => {
            expect_max(command, &args, 2)?;
            let province = province_id_arg(command, &args, world)?;
            let country = country_arg(world, command, &args, 1, "country_tag")?;
            Ok(ConsoleAction::Command(Command::SetController {
                province,
                country,
            }))
        }
        "annex" => {
            expect_max(command, &args, 2)?;
            let target = country_arg(world, command, &args, 0, "target_tag")?;
            let by = country_arg(world, command, &args, 1, "by_tag")?;
            Ok(ConsoleAction::Command(Command::Annex { target, by }))
        }
        "mapmode" => {
            expect_max(command, &args, 1)?;
            let name = arg(command, &args, 0, "mode")?;
            let mode = match name.to_lowercase().as_str() {
                "country" => MapMode::Country,
                "state" => MapMode::State,
                "province" => MapMode::Province,
                _ => return Err(ParseError::UnknownMapMode(name.to_string())),
            };
            Ok(ConsoleAction::Command(Command::SetMapMode(mode)))
        }
        "reload" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleAction::Command(Command::ReloadData))
        }
        _ => unreachable!("canonical_command returned an unknown command: {command}"),
    }
}

/// プレフィックスに前方一致する数値 ID の候補(数値順)。
fn id_candidates(ids: impl Iterator<Item = u16>, prefix: &str) -> Vec<String> {
    let mut ids: Vec<u16> = ids
        .filter(|id| *id != 0)
        .filter(|id| id.to_string().starts_with(prefix))
        .collect();
    ids.sort_unstable();
    ids.into_iter().map(|id| id.to_string()).collect()
}

/// オートコンプリート候補(入力全体を置き換える完成形の文字列、ソート済み)。
///
/// - 第 1 トークン: 正規コマンド名のみを前方一致で返す。
/// - 引数: 入力されたコマンド表記(エイリアス含む)を維持したまま候補を組み立てる。
pub fn autocomplete_candidates(world: &World, prefix: &str) -> Vec<String> {
    let text = prefix.trim_start();
    let ends_with_space = text.ends_with(char::is_whitespace);
    let tokens: Vec<&str> = text.split_whitespace().collect();

    let (done, current): (&[&str], &str) = match tokens.split_last() {
        Some((last, rest)) if !ends_with_space => (rest, last),
        _ => (tokens.as_slice(), ""),
    };
    let current_lc = current.to_lowercase();

    let mut out: Vec<String> = Vec::new();
    if done.is_empty() {
        // COMMAND_NAMES はソート済み。
        out.extend(
            COMMAND_NAMES
                .iter()
                .filter(|n| n.starts_with(&current_lc))
                .map(|n| (*n).to_string()),
        );
        return out;
    }

    let command = canonical_command(&done[0].to_lowercase());
    let base = format!("{} ", done.join(" "));
    let names: Vec<String> = match command.and_then(|c| arg_kind(c, done.len() - 1)) {
        Some(ArgKind::StateId) => id_candidates(world.states.iter().map(|s| s.id.0), &current_lc),
        Some(ArgKind::ProvinceId) => {
            id_candidates(world.provinces.iter().map(|p| p.id.0), &current_lc)
        }
        Some(ArgKind::Country) => {
            let mut tags: Vec<String> = world
                .countries
                .iter()
                .filter(|c| c.id.0 != 0 && !c.tag.eq_ignore_ascii_case("NONE"))
                .filter(|c| c.tag.to_lowercase().starts_with(&current_lc))
                .map(|c| c.tag.clone())
                .collect();
            tags.sort();
            tags
        }
        Some(ArgKind::MapMode) => {
            let mut modes: Vec<String> = MAP_MODE_NAMES
                .iter()
                .filter(|n| n.starts_with(&current_lc))
                .map(|n| (*n).to_string())
                .collect();
            modes.sort();
            modes
        }
        None => Vec::new(),
    };
    out.extend(names.into_iter().map(|n| format!("{base}{n}")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_world;

    #[test]
    fn parses_basic_commands() {
        let w = sample_world();
        assert_eq!(parse_console_line(&w, "help").unwrap(), ConsoleAction::Help);
        assert_eq!(parse_console_line(&w, "?").unwrap(), ConsoleAction::Help);
        assert_eq!(parse_console_line(&w, "CLS").unwrap(), ConsoleAction::Clear);
        assert_eq!(
            parse_console_line(&w, "info").unwrap(),
            ConsoleAction::Info(None)
        );
        assert_eq!(
            parse_console_line(&w, "info 2").unwrap(),
            ConsoleAction::Info(Some(ProvinceId(2)))
        );
        assert_eq!(
            parse_console_line(&w, " setowner 1 bbb ").unwrap(),
            ConsoleAction::Command(Command::SetOwner {
                state: StateId(1),
                country: CountryId(2)
            })
        );
        assert_eq!(
            parse_console_line(&w, "set_owner 1 bbb").unwrap(),
            ConsoleAction::Command(Command::SetOwner {
                state: StateId(1),
                country: CountryId(2)
            })
        );
        assert_eq!(
            parse_console_line(&w, "annex AAA CCC").unwrap(),
            ConsoleAction::Command(Command::Annex {
                target: CountryId(1),
                by: CountryId(3)
            })
        );
        assert_eq!(
            parse_console_line(&w, "mapmode State").unwrap(),
            ConsoleAction::Command(Command::SetMapMode(MapMode::State))
        );
        assert_eq!(
            parse_console_line(&w, "map_mode province").unwrap(),
            ConsoleAction::Command(Command::SetMapMode(MapMode::Province))
        );
        assert_eq!(
            parse_console_line(&w, "reload").unwrap(),
            ConsoleAction::Command(Command::ReloadData)
        );
    }

    #[test]
    fn reports_errors() {
        let w = sample_world();
        assert_eq!(parse_console_line(&w, "  "), Err(ParseError::Empty));
        assert!(matches!(
            parse_console_line(&w, "foo"),
            Err(ParseError::UnknownCommand { .. })
        ));
        assert!(matches!(
            parse_console_line(&w, "setowner 1"),
            Err(ParseError::MissingArgument { .. })
        ));
        assert!(matches!(
            parse_console_line(&w, "setowner x AAA"),
            Err(ParseError::InvalidNumber { .. })
        ));
        assert_eq!(
            parse_console_line(&w, "setowner 9 AAA"),
            Err(ParseError::UnknownState(StateId(9)))
        );
        assert_eq!(
            parse_console_line(&w, "setowner 0 AAA"),
            Err(ParseError::UnknownState(StateId(0)))
        );
        assert_eq!(
            parse_console_line(&w, "setcontroller 0 AAA"),
            Err(ParseError::UnknownProvince(ProvinceId(0)))
        );
        assert_eq!(
            parse_console_line(&w, "info 0"),
            Err(ParseError::UnknownProvince(ProvinceId(0)))
        );
        assert!(matches!(
            parse_console_line(&w, "annex AAA ZZZ"),
            Err(ParseError::UnknownCountryTag(_))
        ));
        assert!(matches!(
            parse_console_line(&w, "mapmode foo"),
            Err(ParseError::UnknownMapMode(_))
        ));
        assert!(matches!(
            parse_console_line(&w, "help me"),
            Err(ParseError::TooManyArguments { .. })
        ));
    }

    #[test]
    fn autocomplete() {
        let w = sample_world();
        assert_eq!(
            autocomplete_candidates(&w, ""),
            vec![
                "annex",
                "clear",
                "help",
                "info",
                "mapmode",
                "reload",
                "setcontroller",
                "setowner"
            ]
        );
        assert_eq!(
            autocomplete_candidates(&w, "se"),
            vec!["setcontroller", "setowner"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "set_owner 1 b"),
            vec!["set_owner 1 BBB"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "annex "),
            vec!["annex AAA", "annex BBB", "annex CCC"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "map_mode p"),
            vec!["map_mode province"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "setowner "),
            vec!["setowner 1", "setowner 2"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "setcontroller "),
            vec!["setcontroller 1", "setcontroller 2", "setcontroller 3"]
        );
        assert!(autocomplete_candidates(&w, "info ").len() == 3);
        assert!(!help_text().is_empty());
        assert!(help_text().contains("setowner 6 EJP"));
    }
}
