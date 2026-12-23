//! コンソール入力のパーサ (コア側: シミュレーションコマンドと問い合わせのみ)。
//!
//! 表示・再生制御 (`pause` / `speed` / `tick` / `mapmode` / `reload` / `help` / `clear`) は
//! `gsg-app` の 1 段目パーサが先に処理し、一致しなかった入力だけがここへ渡される (2 段パース)。
//! コアのパーサーが返すのは [`SimCommand`] と、状態を変えない問い合わせ [`Query`] のみ。
//!
//! 対応コマンド(正規名 / エイリアス):
//! - `info [province_id]` (問い合わせ)
//! - `setowner <state_id> <realm_tag>` / `set_owner`
//! - `setcontroller <province_id> <realm_tag>` / `set_controller`
//! - `annex <target_tag> <by_tag>`
//! - `setparent <tag> <parent_tag|none>` / `set_parent` (宗主の設定。`none` で独立)
//! - `adj [province_id]` (問い合わせ)
//! - `path <from_id> <to_id> [same_owner]` / `path clear` (問い合わせ)
//! - `hash` (問い合わせ: `data_hash` と `state_hash` を表示)
//! - `spawn <realm_tag> <province_id>` (ユニット配置)
//! - `move <unit_id> <province_id>` / `stop <unit_id>` / `disband <unit_id>` (ユニット操作)
//! - `war <tag> <tag>` / `peace <tag> <tag> [cede]` (宣戦・講和。M5b: `cede` で割譲講和)
//! - `propose <from> <to> [cede]` / `respond <from> <to> <yes|no>` (M5b Step 2: 講和の提案と応答)
//! - `ally <tag> <tag>` / `form_alliance` (M6 開発者用: 同盟を結ばせる)、`propose_ally <from> <to>` /
//!   `respond_ally <from> <to> <yes|no>` (同盟の提案と応答)、`unally <tag> <tag>` / `break_alliance` (同盟の破棄)
//! - `coalition <tag> <target>` / `join_coalition`、`leave_coalition <tag> <target>` (M6: 包囲網)
//! - `units [realm_tag]` (問い合わせ: ユニット一覧)
//! - `battles` (問い合わせ: 進行中の戦闘の一覧)
//! - `setstrength <unit_id> <value>` / `set_strength` (デバッグ: 兵力の設定)
//! - `recruit <realm_tag> <province_id>` (部隊編成。資源を払う)
//! - `realms` (問い合わせ: Realm ごとの資源・支配率と決着)
//! - `buildings [province_id | state <state_id>]` (問い合わせ: M7d-2 の施設の枠・レベル・建設中)
//! - `projects [realm_tag]` (問い合わせ: M7d-1 のプロジェクトの枠・進行中・始められるもの)、
//!   `start_project <realm_tag> <project_id> [target]` / `cancel_project <realm_tag> <project_id> [target]`
//!   (対象はステートか県の番号、または相手国のタグ)
//! - `ai <realm_tag> <on|off>` / `setai` / `set_ai` (AI 担当の切り替え)
//!
//! コマンド名・国タグは大文字小文字を区別しない。

use crate::cession::PeaceTerms;
use crate::command::SimCommand;
use crate::projects::{ProjectTarget, ProjectTargetType};
use crate::types::{ModifierPlace, ParseError, ProvinceId, RealmId, StateId, UnitId};
use crate::world::World;

/// 状態を変えない問い合わせ。型は `gsg-core` が持ち、実行は呼び出し側 (`gsg-app`) が行う。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    /// `info [province_id]`: プロヴィンス情報 (省略時は選択中プロヴィンス)。
    Info(Option<ProvinceId>),
    /// `adj [province_id]`: 隣接一覧の表示 (省略時は選択中プロヴィンス)。
    Adj(Option<ProvinceId>),
    /// `path <from> <to> [same_owner]`: 経路探索の実行 (呼び出し側が `Pathfinder` を保持して実行する)。
    /// `same_owner` は `Province.controller` が始点と **直接一致** するプロヴィンスのみ通行可。
    Path {
        from: ProvinceId,
        to: ProvinceId,
        same_owner: bool,
    },
    /// `path clear`: 保持中の経路表示を消去。
    PathClear,
    /// `hash`: `data_hash` (静的データ) と `state_hash` (動的状態) を 16 進で表示。
    Hash,
    /// `units [realm_tag]`: ユニット一覧 (省略時は全ユニット。指定時はその Realm が直接所有するもの)。
    Units(Option<RealmId>),
    /// `battles`: 進行中の戦闘の一覧。
    Battles,
    /// `realms`: Realm ごとの資源・支配地・陣営の支配率と、決着の有無。
    Realms,
    /// `eval [@TAG:] <式>` (M4b-1): 式を評価して表示する。`@TAG:` を付けると `realm` にその陣営を束縛する。
    Eval {
        realm: Option<RealmId>,
        expr: String,
    },
    /// `decisions [realm_tag]` (M4b-2): 決定 (実行できるか) と保留中のイベントの一覧。
    Decisions(Option<RealmId>),
    /// `projects [realm_tag]` (M7d-1): プロジェクトの枠・進行中のもの・始められるものの一覧。
    Projects(Option<RealmId>),
    /// `buildings [province_id | state <state_id>]` (M7d-2): 施設の枠・レベル・建設中の一覧。
    Buildings(Option<ModifierPlace>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsoleAction {
    /// シミュレーション状態を変えるコマンド。
    Sim(SimCommand),
    /// 状態を変えない問い合わせ。
    Query(Query),
}

/// 正規コマンド名(ソート済み)。補完の第一候補に使う。
const COMMAND_NAMES: &[&str] = &[
    "adj",
    "ai",
    "ally",
    "annex",
    "battles",
    "buildings",
    "cancel_project",
    "choose",
    "coalition",
    "decide",
    "decisions",
    "disband",
    "eval",
    "hash",
    "info",
    "leave_coalition",
    "move",
    "path",
    "peace",
    "projects",
    "propose",
    "propose_ally",
    "realms",
    "recruit",
    "respond",
    "respond_ally",
    "setcontroller",
    "setowner",
    "setparent",
    "setstrength",
    "setvar",
    "spawn",
    "start_project",
    "stop",
    "unally",
    "units",
    "war",
];

const SAME_OWNER: &str = "same_owner";
/// `setparent <tag> none`: 宗主を外して独立させる。
const NO_PARENT: &str = "none";
const PATH_CLEAR: &str = "clear";
/// `ai <tag> on|off` の値 (補完候補の順)。
const AI_SWITCHES: [&str; 2] = ["off", "on"];
/// `respond <from> <to> yes|no` の値 (補完候補の順)。
const PEACE_ANSWERS: [&str; 2] = ["no", "yes"];

/// 入力されたコマンド名を正規名へ解決する(大文字小文字は無視)。
fn canonical_command(name: &str) -> Option<&'static str> {
    match name {
        "info" => Some("info"),
        "setowner" | "set_owner" => Some("setowner"),
        "setcontroller" | "set_controller" => Some("setcontroller"),
        "annex" => Some("annex"),
        "setparent" | "set_parent" => Some("setparent"),
        "adj" => Some("adj"),
        "path" => Some("path"),
        "hash" => Some("hash"),
        "spawn" => Some("spawn"),
        "move" => Some("move"),
        "stop" => Some("stop"),
        "disband" => Some("disband"),
        "war" => Some("war"),
        "peace" => Some("peace"),
        "propose" | "propose_peace" => Some("propose"),
        "respond" | "respond_peace" => Some("respond"),
        "ally" | "form_alliance" => Some("ally"),
        "propose_ally" | "propose_alliance" => Some("propose_ally"),
        "respond_ally" | "respond_alliance" => Some("respond_ally"),
        "unally" | "break_alliance" => Some("unally"),
        "coalition" | "join_coalition" => Some("coalition"),
        "leave_coalition" => Some("leave_coalition"),
        "units" => Some("units"),
        "battles" => Some("battles"),
        "setstrength" | "set_strength" => Some("setstrength"),
        "recruit" => Some("recruit"),
        "realms" => Some("realms"),
        "ai" | "setai" | "set_ai" => Some("ai"),
        "eval" => Some("eval"),
        "setvar" | "set_var" => Some("setvar"),
        "decide" | "decision" | "execute_decision" => Some("decide"),
        "choose" | "choose_event_option" => Some("choose"),
        "decisions" | "events" => Some("decisions"),
        "buildings" => Some("buildings"),
        "projects" => Some("projects"),
        "start_project" => Some("start_project"),
        "cancel_project" => Some("cancel_project"),
        _ => None,
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum ArgKind {
    StateId,
    ProvinceId,
    Realm,
    Unit,
}

/// 正規コマンドの `idx` 番目(0 始まり)の引数の種類。
fn arg_kind(command: &str, idx: usize) -> Option<ArgKind> {
    match (command, idx) {
        ("setowner", 0) => Some(ArgKind::StateId),
        ("setowner", 1) | ("setcontroller", 1) | ("annex", 0 | 1) | ("setparent", 0 | 1) => {
            Some(ArgKind::Realm)
        }
        ("spawn" | "recruit" | "ai" | "decide" | "choose" | "decisions", 0)
        | ("war" | "peace" | "propose" | "respond", 0 | 1)
        | (
            "ally" | "propose_ally" | "respond_ally" | "unally" | "coalition" | "leave_coalition",
            0 | 1,
        )
        | ("units" | "projects" | "start_project" | "cancel_project", 0) => Some(ArgKind::Realm),
        ("setcontroller", 0) | ("info", 0) | ("adj", 0) | ("buildings", 0) | ("spawn" | "move" | "recruit", 1) => {
            Some(ArgKind::ProvinceId)
        }
        ("move" | "stop" | "disband" | "setstrength", 0) => Some(ArgKind::Unit),
        _ => None,
    }
}

/// コア側コマンドのヘルプ文字列 (`gsg-app` が自身のコマンド分と結合して表示する)。
pub fn help_text() -> &'static str {
    "シミュレーション / 問い合わせ / Simulation & queries:\n\
     \x20 info [province_id]                 プロヴィンス情報を表示 / show province info\n\
     \x20 setowner <state_id> <TAG>          ステートの所有国を変更 / change state owner\n\
     \x20   (alias: set_owner)\n\
     \x20 setcontroller <province_id> <TAG>   プロヴィンスの占領国を変更 / change province controller\n\
     \x20   (alias: set_controller)\n\
     \x20 annex <TARGET_TAG> <BY_TAG>        国を併合 / annex a realm\n\
     \x20 setparent <TAG> <PARENT_TAG|none>   宗主を設定 (none で独立) / set suzerain\n\
     \x20   (alias: set_parent)\n\
     \x20 adj [province_id]                   隣接プロヴィンスを表示 / list adjacent provinces\n\
     \x20 path <from_id> <to_id> [same_owner] 経路探索 (same_owner: 同一占領国のみ通行) / find a path\n\
     \x20 path clear                          経路表示を消去 / clear the path overlay\n\
     \x20 hash                                data_hash / state_hash を表示 / show data & state hashes\n\
     \x20 spawn <TAG> <province_id> [type]    ユニットを配置 / spawn a unit\n\
     \x20 move <unit_id> <province_id>        ユニットを移動 / move a unit\n\
     \x20 stop <unit_id>                      ユニットの移動を中止 / stop a unit\n\
     \x20 disband <unit_id>                   ユニットを解散 / disband a unit\n\
     \x20 war <TAG> <TAG>                     宣戦 (最上位陣営どうし) / declare war\n\
     \x20 peace <TAG> <TAG> [cede]            講和 (占領を解除。cede で占領地を割譲、首都は除く) / make peace\n\
     \x20 propose <FROM> <TO> [cede]         講和を提案 (AI はその場で判定、プレイヤーには保留) / propose peace\n\
     \x20 respond <FROM> <TO> <yes|no>       FROM からの講和の提案に TO が答える / answer a peace proposal\n\
     \x20 ally <TAG> <TAG>                    同盟を結ばせる (開発者用。条件を飛ばす) / form an alliance (debug)\n\
     \x20 propose_ally <FROM> <TO>            同盟を提案 (AI はその場で判定、プレイヤーには保留) / propose an alliance\n\
     \x20 respond_ally <FROM> <TO> <yes|no>   FROM からの同盟の提案に TO が答える / answer an alliance proposal\n\
     \x20 unally <TAG> <TAG>                  同盟を破棄 (停戦が始まる) / break an alliance\n\
     \x20 coalition <TAG> <TARGET>            TARGET への包囲網に加わる / join a coalition\n\
     \x20 leave_coalition <TAG> <TARGET>      TARGET への包囲網から抜ける / leave a coalition\n\
     \x20 units [TAG]                         ユニット一覧 (兵力つき) / list units\n\
     \x20 battles                             進行中の戦闘の一覧 / list ongoing battles\n\
     \x20 setstrength <unit_id> <value>       兵力を設定 (デバッグ) / set unit strength\n\
     \x20   (alias: set_strength)\n\
     \x20 recruit <TAG> <province_id> [type]  部隊を編成 (資源を払う) / recruit a unit\n\
     \x20 realms                              資源・支配率・決着を表示 / list stockpiles & land control\n\
     \x20 ai <TAG> <on|off>                   AI 担当を切り替え / toggle NPC AI control\n\
     \x20   (alias: setai, set_ai)\n\
     \x20 decisions [TAG]                     決定と保留中のイベントを表示 / list decisions & pending events\n\
     \x20 decide <TAG> <decision_id>          決定を実行 / execute a decision\n\
     \x20 choose <TAG> <pending_id> <option>  イベントの選択肢を選ぶ (0 始まり) / choose an event option\n\
     \x20 buildings [id | state <id>]         県 (とそのステート) かステートの施設を表示 / list buildings\n\
     \x20 projects [TAG]                      プロジェクトの枠・進行中・始められるものを表示 / list projects\n\
     \x20 start_project <TAG> <id> [target]   プロジェクトを始める (対象: 番号かタグ) / start a project\n\
     \x20 cancel_project <TAG> <id> [target]  プロジェクトをやめる / cancel a project\n\
     \n\
     例 / Examples:\n\
     \x20 setowner 6 EJP\n\
     \x20 setcontroller 34 EJP\n\
     \x20 annex WJP EJP\n\
     \x20 setparent KYU WJP\n\
     \x20 war EJP WJP\n\
     \x20 move 1 24\n\
     \x20 eval @EJP: realm.strength / max(realm.land_count, 1)\n\
     \x20 setvar realm.morale EJP realm.morale + 0.1\n\
     \x20 path 1 47"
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

fn realm_arg(
    world: &World,
    command: &str,
    args: &[&str],
    idx: usize,
    name: &'static str,
) -> Result<RealmId, ParseError> {
    let tag = arg(command, args, idx, name)?;
    world
        .realm_by_tag(tag)
        .ok_or_else(|| ParseError::UnknownRealmTag(tag.to_string()))
}

/// M4d: 任意の部隊の種類の id (`unit_types.json` にあるもの)。
fn unit_type_arg(world: &World, args: &[&str], idx: usize) -> Result<Option<String>, ParseError> {
    match args.get(idx) {
        None => Ok(None),
        Some(t) => {
            let t = t.to_lowercase();
            if world.catalog.unit_type_by_id(&t).is_none() {
                return Err(ParseError::UnknownUnitType(t));
            }
            Ok(Some(t))
        }
    }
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

fn province_arg(
    command: &str,
    args: &[&str],
    idx: usize,
    name: &'static str,
    world: &World,
) -> Result<ProvinceId, ParseError> {
    let id = ProvinceId(parse_u16(command, name, arg(command, args, idx, name)?)?);
    if id.0 == 0 || world.province(id).is_none() {
        return Err(ParseError::UnknownProvince(id));
    }
    Ok(id)
}

fn unit_arg(command: &str, args: &[&str], world: &World) -> Result<UnitId, ParseError> {
    let value = arg(command, args, 0, "unit_id")?;
    let id = UnitId(value.parse::<u32>().map_err(|_| ParseError::InvalidNumber {
        command: command.to_string(),
        argument: "unit_id",
        value: value.to_string(),
    })?);
    if world.unit(id).is_none() {
        return Err(ParseError::UnknownUnit(id));
    }
    Ok(id)
}

fn province_id_arg(command: &str, args: &[&str], world: &World) -> Result<ProvinceId, ParseError> {
    province_arg(command, args, 0, "province_id", world)
}

/// M7d-1: プロジェクトの対象。書き方は `target_type` で決まる (ステートと県は番号、相手国はタグ、対象の無いものは
/// 書かない)。無い id は対象なしとして渡し、コマンドの適用でエラーにする。
fn project_target_arg(
    world: &World,
    command: &str,
    args: &[&str],
    project: &str,
) -> Result<ProjectTarget, ParseError> {
    let data = world.projects();
    let Some(p) = data.index(project).and_then(|k| data.get(k)) else {
        return Ok(ProjectTarget::None);
    };
    Ok(match p.target_type {
        ProjectTargetType::None => {
            expect_max(command, args, 2)?;
            ProjectTarget::None
        }
        ProjectTargetType::State => {
            let id = StateId(parse_u16(command, "state_id", arg(command, args, 2, "state_id")?)?);
            if id.0 == 0 || world.state(id).is_none() {
                return Err(ParseError::UnknownState(id));
            }
            ProjectTarget::State(id)
        }
        ProjectTargetType::Province => {
            ProjectTarget::Province(province_arg(command, args, 2, "province_id", world)?)
        }
        ProjectTargetType::Realm => ProjectTarget::Realm(realm_arg(world, command, args, 2, "target_tag")?),
    })
}

/// 先頭から `n` 語を飛ばした残り (式の中の空白をそのまま残す)。
fn rest_after(input: &str, n: usize) -> &str {
    let mut rest = input.trim_start();
    for _ in 0..n {
        rest = match rest.find(char::is_whitespace) {
            Some(i) => rest[i..].trim_start(),
            None => "",
        };
    }
    rest.trim()
}

/// 1 行の入力をパースする。コア側コマンド以外は `UnknownCommand` (app 側コマンドは呼び出し側が先に処理する)。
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
        "info" => {
            expect_max(command, &args, 1)?;
            match args.first() {
                None => Ok(ConsoleAction::Query(Query::Info(None))),
                Some(_) => {
                    let id = province_id_arg(command, &args, world)?;
                    Ok(ConsoleAction::Query(Query::Info(Some(id))))
                }
            }
        }
        "setowner" => {
            expect_max(command, &args, 2)?;
            let state = state_id_arg(command, &args, world)?;
            let realm = realm_arg(world, command, &args, 1, "realm_tag")?;
            Ok(ConsoleAction::Sim(SimCommand::SetOwner { state, realm }))
        }
        "setcontroller" => {
            expect_max(command, &args, 2)?;
            let province = province_id_arg(command, &args, world)?;
            let realm = realm_arg(world, command, &args, 1, "realm_tag")?;
            Ok(ConsoleAction::Sim(SimCommand::SetController {
                province,
                realm,
            }))
        }
        "annex" => {
            expect_max(command, &args, 2)?;
            let target = realm_arg(world, command, &args, 0, "target_tag")?;
            let by = realm_arg(world, command, &args, 1, "by_tag")?;
            Ok(ConsoleAction::Sim(SimCommand::Annex { target, by }))
        }
        "setparent" => {
            expect_max(command, &args, 2)?;
            let realm = realm_arg(world, command, &args, 0, "realm_tag")?;
            let parent_tag = arg(command, &args, 1, "parent_tag")?;
            let parent = if parent_tag.eq_ignore_ascii_case(NO_PARENT) {
                None
            } else {
                Some(realm_arg(world, command, &args, 1, "parent_tag")?)
            };
            Ok(ConsoleAction::Sim(SimCommand::SetParent { realm, parent }))
        }
        "adj" => {
            expect_max(command, &args, 1)?;
            match args.first() {
                None => Ok(ConsoleAction::Query(Query::Adj(None))),
                Some(_) => Ok(ConsoleAction::Query(Query::Adj(Some(province_id_arg(
                    command, &args, world,
                )?)))),
            }
        }
        "path" => {
            if args
                .first()
                .is_some_and(|a| a.eq_ignore_ascii_case(PATH_CLEAR))
            {
                expect_max(command, &args, 1)?;
                return Ok(ConsoleAction::Query(Query::PathClear));
            }
            expect_max(command, &args, 3)?;
            let from = province_arg(command, &args, 0, "from_id", world)?;
            let to = province_arg(command, &args, 1, "to_id", world)?;
            let same_owner = match args.get(2) {
                None => false,
                Some(opt) if opt.eq_ignore_ascii_case(SAME_OWNER) => true,
                Some(opt) => {
                    return Err(ParseError::UnknownOption {
                        command: command.to_string(),
                        option: (*opt).to_string(),
                    })
                }
            };
            Ok(ConsoleAction::Query(Query::Path {
                from,
                to,
                same_owner,
            }))
        }
        "hash" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleAction::Query(Query::Hash))
        }
        "spawn" => {
            expect_max(command, &args, 3)?;
            let owner = realm_arg(world, command, &args, 0, "realm_tag")?;
            let province = province_arg(command, &args, 1, "province_id", world)?;
            let unit_type = unit_type_arg(world, &args, 2)?;
            Ok(ConsoleAction::Sim(SimCommand::SpawnUnit {
                owner,
                province,
                unit_type,
            }))
        }
        "move" => {
            expect_max(command, &args, 2)?;
            let unit = unit_arg(command, &args, world)?;
            let to = province_arg(command, &args, 1, "province_id", world)?;
            Ok(ConsoleAction::Sim(SimCommand::MoveUnit { unit, to }))
        }
        "stop" => {
            expect_max(command, &args, 1)?;
            let unit = unit_arg(command, &args, world)?;
            Ok(ConsoleAction::Sim(SimCommand::StopUnit { unit }))
        }
        "disband" => {
            expect_max(command, &args, 1)?;
            let unit = unit_arg(command, &args, world)?;
            Ok(ConsoleAction::Sim(SimCommand::DisbandUnit { unit }))
        }
        "war" => {
            expect_max(command, &args, 2)?;
            let a = realm_arg(world, command, &args, 0, "realm_tag")?;
            let b = realm_arg(world, command, &args, 1, "realm_tag")?;
            Ok(ConsoleAction::Sim(SimCommand::DeclareWar { a, b }))
        }
        "peace" | "propose" => {
            // M5b: `peace <TAG> <TAG> [cede|white]` (省略時は白紙講和)。M5b Step 2: `propose` も同じ形。
            expect_max(command, &args, 3)?;
            let a = realm_arg(world, command, &args, 0, "realm_tag")?;
            let b = realm_arg(world, command, &args, 1, "realm_tag")?;
            let terms = match args.get(2).map(|t| t.to_ascii_lowercase()) {
                None => PeaceTerms::White,
                Some(t) if t == "white" => PeaceTerms::White,
                Some(t) if t == "cede" || t == "cede_occupied" => PeaceTerms::CedeOccupied,
                Some(_) => {
                    return Err(ParseError::UnknownOption {
                        command: command.to_string(),
                        option: args[2].to_string(),
                    })
                }
            };
            Ok(ConsoleAction::Sim(if command == "peace" {
                SimCommand::MakePeace { a, b, terms }
            } else {
                SimCommand::ProposePeace { from: a, to: b, terms }
            }))
        }
        "respond" => {
            // M5b Step 2: `respond <FROM> <TO> <yes|no>` (TO が FROM の提案に答える)。
            expect_max(command, &args, 3)?;
            let from = realm_arg(world, command, &args, 0, "from_tag")?;
            let to = realm_arg(world, command, &args, 1, "to_tag")?;
            let accept = match args.get(2).map(|t| t.to_ascii_lowercase()) {
                Some(t) if matches!(t.as_str(), "yes" | "y" | "accept") => true,
                Some(t) if matches!(t.as_str(), "no" | "n" | "reject") => false,
                Some(_) => {
                    return Err(ParseError::UnknownOption {
                        command: command.to_string(),
                        option: args[2].to_string(),
                    })
                }
                None => {
                    return Err(ParseError::MissingArgument {
                        command: command.to_string(),
                        argument: "yes|no",
                    })
                }
            };
            Ok(ConsoleAction::Sim(SimCommand::RespondPeace { from, to, accept }))
        }
        "ally" | "unally" | "propose_ally" | "coalition" | "leave_coalition" => {
            // M6: 2 つの陣営をとるコマンド。
            expect_max(command, &args, 2)?;
            let a = realm_arg(world, command, &args, 0, "realm_tag")?;
            let b = realm_arg(world, command, &args, 1, "realm_tag")?;
            Ok(ConsoleAction::Sim(match command {
                "ally" => SimCommand::FormAlliance { a, b },
                "unally" => SimCommand::BreakAlliance { a, b },
                "propose_ally" => SimCommand::ProposeAlliance { from: a, to: b },
                "coalition" => SimCommand::JoinCoalition { realm: a, target: b },
                _ => SimCommand::LeaveCoalition { realm: a, target: b },
            }))
        }
        "respond_ally" => {
            // M6: `respond_ally <FROM> <TO> <yes|no>` (TO が FROM の同盟の提案に答える)。
            expect_max(command, &args, 3)?;
            let from = realm_arg(world, command, &args, 0, "from_tag")?;
            let to = realm_arg(world, command, &args, 1, "to_tag")?;
            let accept = match args.get(2).map(|t| t.to_ascii_lowercase()) {
                Some(t) if matches!(t.as_str(), "yes" | "y" | "accept") => true,
                Some(t) if matches!(t.as_str(), "no" | "n" | "reject") => false,
                Some(_) => {
                    return Err(ParseError::UnknownOption {
                        command: command.to_string(),
                        option: args[2].to_string(),
                    })
                }
                None => {
                    return Err(ParseError::MissingArgument {
                        command: command.to_string(),
                        argument: "yes|no",
                    })
                }
            };
            Ok(ConsoleAction::Sim(SimCommand::RespondAlliance { from, to, accept }))
        }
        "units" => {
            expect_max(command, &args, 1)?;
            match args.first() {
                None => Ok(ConsoleAction::Query(Query::Units(None))),
                Some(_) => Ok(ConsoleAction::Query(Query::Units(Some(realm_arg(
                    world, command, &args, 0, "realm_tag",
                )?)))),
            }
        }
        "battles" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleAction::Query(Query::Battles))
        }
        "recruit" => {
            expect_max(command, &args, 3)?;
            let owner = realm_arg(world, command, &args, 0, "realm_tag")?;
            let province = province_arg(command, &args, 1, "province_id", world)?;
            let unit_type = unit_type_arg(world, &args, 2)?;
            Ok(ConsoleAction::Sim(SimCommand::RecruitUnit {
                owner,
                province,
                unit_type,
            }))
        }
        "realms" => {
            expect_max(command, &args, 0)?;
            Ok(ConsoleAction::Query(Query::Realms))
        }
        "decisions" => {
            expect_max(command, &args, 1)?;
            match args.first() {
                None => Ok(ConsoleAction::Query(Query::Decisions(None))),
                Some(_) => Ok(ConsoleAction::Query(Query::Decisions(Some(realm_arg(
                    world,
                    command,
                    &args,
                    0,
                    "realm_tag",
                )?)))),
            }
        }
        "decide" => {
            expect_max(command, &args, 2)?;
            let realm = realm_arg(world, command, &args, 0, "realm_tag")?;
            let decision = arg(command, &args, 1, "decision_id")?.to_string();
            Ok(ConsoleAction::Sim(SimCommand::ExecuteDecision {
                realm,
                decision,
            }))
        }
        "projects" => {
            expect_max(command, &args, 1)?;
            let realm = match args.first() {
                None => None,
                Some(_) => Some(realm_arg(world, command, &args, 0, "realm_tag")?),
            };
            Ok(ConsoleAction::Query(Query::Projects(realm)))
        }
        "buildings" => {
            expect_max(command, &args, 2)?;
            let place = match args.first() {
                None => None,
                Some(&"state") => {
                    let id = StateId(parse_u16(command, "state_id", arg(command, &args, 1, "state_id")?)?);
                    if id.0 == 0 || world.state(id).is_none() {
                        return Err(ParseError::UnknownState(id));
                    }
                    Some(ModifierPlace::State(id))
                }
                Some(_) => {
                    expect_max(command, &args, 1)?;
                    Some(ModifierPlace::Province(province_arg(command, &args, 0, "province_id", world)?))
                }
            };
            Ok(ConsoleAction::Query(Query::Buildings(place)))
        }
        "start_project" | "cancel_project" => {
            expect_max(command, &args, 3)?;
            let realm = realm_arg(world, command, &args, 0, "realm_tag")?;
            let project = arg(command, &args, 1, "project_id")?.to_string();
            let target = project_target_arg(world, command, &args, &project)?;
            Ok(ConsoleAction::Sim(if command == "start_project" {
                SimCommand::StartProject { realm, project, target }
            } else {
                SimCommand::CancelProject { realm, project, target }
            }))
        }
        "choose" => {
            expect_max(command, &args, 3)?;
            let realm = realm_arg(world, command, &args, 0, "realm_tag")?;
            let pending_text = arg(command, &args, 1, "pending_id")?;
            let option_text = arg(command, &args, 2, "option")?;
            let pending = pending_text
                .parse::<u32>()
                .map_err(|_| ParseError::UnknownOption {
                    command: command.to_string(),
                    option: pending_text.to_string(),
                })?;
            let option = option_text
                .parse::<u8>()
                .map_err(|_| ParseError::UnknownOption {
                    command: command.to_string(),
                    option: option_text.to_string(),
                })?;
            Ok(ConsoleAction::Sim(SimCommand::ChooseEventOption {
                realm,
                pending,
                option,
            }))
        }
        "ai" => {
            expect_max(command, &args, 2)?;
            let realm = realm_arg(world, command, &args, 0, "realm_tag")?;
            let value = arg(command, &args, 1, "on|off")?;
            let enabled = match value.to_lowercase().as_str() {
                "on" | "true" | "1" => true,
                "off" | "false" | "0" => false,
                _ => {
                    return Err(ParseError::UnknownOption {
                        command: command.to_string(),
                        option: value.to_string(),
                    })
                }
            };
            Ok(ConsoleAction::Sim(SimCommand::SetRealmAi { realm, enabled }))
        }
        "eval" => {
            let rest = rest_after(input, 1);
            let (realm, expr) = match rest.split_once(char::is_whitespace) {
                Some((head, tail)) if head.starts_with('@') && head.ends_with(':') => {
                    let tag = &head[1..head.len() - 1];
                    let id = world
                        .realm_by_tag(tag)
                        .filter(|r| r.0 != 0)
                        .ok_or_else(|| ParseError::UnknownRealmTag(tag.to_string()))?;
                    (Some(id), tail.trim())
                }
                _ => (None, rest),
            };
            if expr.is_empty() {
                return Err(ParseError::MissingArgument {
                    command: command.to_string(),
                    argument: "expr",
                });
            }
            Ok(ConsoleAction::Query(Query::Eval {
                realm,
                expr: expr.to_string(),
            }))
        }
        "setvar" => {
            let variable = arg(command, &args, 0, "variable")?.to_string();
            let target_text = arg(command, &args, 1, "target")?;
            let value = rest_after(input, 3);
            if value.is_empty() {
                return Err(ParseError::MissingArgument {
                    command: command.to_string(),
                    argument: "expr",
                });
            }
            let target = if target_text == "-" {
                None
            } else if let Ok(n) = target_text.parse::<u32>() {
                Some(n)
            } else {
                let id = world
                    .realm_by_tag(target_text)
                    .filter(|r| r.0 != 0)
                    .ok_or_else(|| ParseError::UnknownRealmTag(target_text.to_string()))?;
                Some(u32::from(id.0))
            };
            Ok(ConsoleAction::Sim(SimCommand::SetVariable {
                variable,
                target,
                value: value.to_string(),
            }))
        }
        "setstrength" => {
            expect_max(command, &args, 2)?;
            let unit = unit_arg(command, &args, world)?;
            let value = arg(command, &args, 1, "value")?;
            let strength = value
                .parse::<crate::fixed::Fixed>()
                .map_err(|_| ParseError::InvalidNumber {
                    command: command.to_string(),
                    argument: "value",
                    value: value.to_string(),
                })?;
            Ok(ConsoleAction::Sim(SimCommand::SetStrength { unit, strength }))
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

/// コア側コマンドのオートコンプリート候補(入力全体を置き換える完成形の文字列、ソート済み)。
///
/// - 第 1 トークン: コア側の正規コマンド名のみを前方一致で返す (`gsg-app` が自身の分と結合する)。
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
    if matches!(command, Some("respond" | "respond_ally")) && done.len() == 3 {
        out.extend(
            PEACE_ANSWERS
                .iter()
                .filter(|v| v.starts_with(&current_lc))
                .map(|v| format!("{base}{v}")),
        );
        return out;
    }
    if command == Some("ai") && done.len() == 2 {
        out.extend(
            AI_SWITCHES
                .iter()
                .filter(|v| v.starts_with(&current_lc))
                .map(|v| format!("{base}{v}")),
        );
        return out;
    }
    if command == Some("path") {
        let mut names: Vec<String> = Vec::new();
        let province_ids = || id_candidates(world.provinces.iter().map(|p| p.id.0), &current_lc);
        let is_clear = done.get(1).is_some_and(|a| a.eq_ignore_ascii_case(PATH_CLEAR));
        match done.len() - 1 {
            0 => {
                if PATH_CLEAR.starts_with(&current_lc) {
                    names.push(PATH_CLEAR.to_string());
                }
                names.extend(province_ids());
            }
            1 if !is_clear => names.extend(province_ids()),
            2 if !is_clear && SAME_OWNER.starts_with(&current_lc) => {
                names.push(SAME_OWNER.to_string());
            }
            _ => {}
        }
        out.extend(names.into_iter().map(|n| format!("{base}{n}")));
        return out;
    }
    let names: Vec<String> = match command.and_then(|c| arg_kind(c, done.len() - 1)) {
        Some(ArgKind::StateId) => id_candidates(world.states.iter().map(|s| s.id.0), &current_lc),
        Some(ArgKind::ProvinceId) => {
            id_candidates(world.provinces.iter().map(|p| p.id.0), &current_lc)
        }
        Some(ArgKind::Unit) => {
            // ユニットは UnitId 昇順に保持されているので数値順のまま。
            world
                .units()
                .iter()
                .map(|u| u.id.0.to_string())
                .filter(|id| id.starts_with(&current_lc))
                .collect()
        }
        Some(ArgKind::Realm) => {
            let mut tags: Vec<String> = world
                .realms
                .iter()
                .filter(|c| c.id.0 != 0 && !c.tag.eq_ignore_ascii_case("NONE"))
                .filter(|c| c.tag.to_lowercase().starts_with(&current_lc))
                .map(|c| c.tag.clone())
                .collect();
            tags.sort();
            // `setparent <tag> none`: 2 番目の引数だけ `none` (独立) も候補にする。
            if command == Some("setparent")
                && done.len() == 2
                && NO_PARENT.starts_with(&current_lc)
            {
                tags.push(NO_PARENT.to_string());
            }
            tags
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

    fn sim(c: SimCommand) -> ConsoleAction {
        ConsoleAction::Sim(c)
    }

    #[test]
    fn parses_sim_commands_and_queries() {
        let w = sample_world();
        assert_eq!(
            parse_console_line(&w, "info").unwrap(),
            ConsoleAction::Query(Query::Info(None))
        );
        assert_eq!(
            parse_console_line(&w, "info 2").unwrap(),
            ConsoleAction::Query(Query::Info(Some(ProvinceId(2))))
        );
        assert_eq!(
            parse_console_line(&w, " setowner 1 bbb ").unwrap(),
            sim(SimCommand::SetOwner {
                state: StateId(1),
                realm: RealmId(2)
            })
        );
        assert_eq!(
            parse_console_line(&w, "set_owner 1 bbb").unwrap(),
            sim(SimCommand::SetOwner {
                state: StateId(1),
                realm: RealmId(2)
            })
        );
        assert_eq!(
            parse_console_line(&w, "annex AAA CCC").unwrap(),
            sim(SimCommand::Annex {
                target: RealmId(1),
                by: RealmId(3)
            })
        );
    }

    #[test]
    fn core_parser_does_not_know_app_commands() {
        let w = sample_world();
        for line in [
            "help", "?", "clear", "cls", "pause", "speed 3", "tick 5", "mapmode state", "map_mode state",
            "reload",
        ] {
            assert!(
                matches!(
                    parse_console_line(&w, line),
                    Err(ParseError::UnknownCommand { .. })
                ),
                "`{line}` はコア側パーサーでは未知のコマンド"
            );
        }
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
            Err(ParseError::UnknownRealmTag(_))
        ));
        assert!(matches!(
            parse_console_line(&w, "info 1 2"),
            Err(ParseError::TooManyArguments { .. })
        ));
    }

    #[test]
    fn parses_hash_query() {
        let w = sample_world();
        assert_eq!(
            parse_console_line(&w, "hash").unwrap(),
            ConsoleAction::Query(Query::Hash)
        );
        assert_eq!(
            parse_console_line(&w, " HASH ").unwrap(),
            ConsoleAction::Query(Query::Hash)
        );
        assert!(matches!(
            parse_console_line(&w, "hash 1"),
            Err(ParseError::TooManyArguments { extra: 1, .. })
        ));
        assert_eq!(autocomplete_candidates(&w, "h"), vec!["hash"]);
        assert!(help_text().contains("hash"));
    }

    #[test]
    fn autocomplete() {
        let w = sample_world();
        assert_eq!(
            autocomplete_candidates(&w, ""),
            vec![
                "adj", "ai", "ally", "annex", "battles", "buildings", "cancel_project", "choose", "coalition", "decide", "decisions",
                "disband", "eval", "hash", "info", "leave_coalition", "move", "path", "peace", "projects", "propose",
                "propose_ally", "realms", "recruit", "respond", "respond_ally", "setcontroller", "setowner",
                "setparent", "setstrength", "setvar", "spawn", "start_project", "stop", "unally", "units", "war"
            ]
        );
        assert_eq!(
            autocomplete_candidates(&w, "se"),
            vec!["setcontroller", "setowner", "setparent", "setstrength", "setvar"]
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
            autocomplete_candidates(&w, "setowner "),
            vec!["setowner 1", "setowner 2"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "setcontroller "),
            vec!["setcontroller 1", "setcontroller 2", "setcontroller 3"]
        );
        assert!(autocomplete_candidates(&w, "info ").len() == 3);
        // app 側コマンドはコア側の補完には出ない。
        assert!(autocomplete_candidates(&w, "map").is_empty());
        assert!(autocomplete_candidates(&w, "speed ").is_empty());
        assert!(!help_text().is_empty());
        assert!(help_text().contains("setowner 6 EJP"));
        assert!(!help_text().contains("mapmode"));
    }

    #[test]
    fn parses_setparent_with_realm_or_none() {
        let w = sample_world();
        let cmd = |l: &str| parse_console_line(&w, l).unwrap();
        assert_eq!(
            cmd("setparent BBB aaa"),
            sim(SimCommand::SetParent {
                realm: RealmId(2),
                parent: Some(RealmId(1))
            })
        );
        assert_eq!(
            cmd(" SET_PARENT ccc None "),
            sim(SimCommand::SetParent {
                realm: RealmId(3),
                parent: None
            })
        );
        let err = |l: &str| parse_console_line(&w, l).unwrap_err();
        assert!(matches!(err("setparent"), ParseError::MissingArgument { .. }));
        assert!(matches!(err("setparent AAA"), ParseError::MissingArgument { .. }));
        assert!(matches!(err("setparent AAA BBB CCC"), ParseError::TooManyArguments { .. }));
        assert_eq!(err("setparent ZZZ AAA"), ParseError::UnknownRealmTag("ZZZ".into()));
        assert_eq!(err("setparent AAA ZZZ"), ParseError::UnknownRealmTag("ZZZ".into()));
        assert!(help_text().contains("setparent <TAG> <PARENT_TAG|none>"));
    }

    #[test]
    fn autocompletes_setparent_tags_and_none() {
        let w = sample_world();
        assert_eq!(
            autocomplete_candidates(&w, "setparent "),
            vec!["setparent AAA", "setparent BBB", "setparent CCC"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "setparent AAA "),
            vec![
                "setparent AAA AAA",
                "setparent AAA BBB",
                "setparent AAA CCC",
                "setparent AAA none"
            ]
        );
        assert_eq!(
            autocomplete_candidates(&w, "set_parent AAA n"),
            vec!["set_parent AAA none"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "setparent AAA b"),
            vec!["setparent AAA BBB"]
        );
        // `none` は 2 番目の引数だけ。3 番目以降は候補なし。
        assert!(autocomplete_candidates(&w, "setparent AAA none ").is_empty());
        assert_eq!(autocomplete_candidates(&w, "setparent n"), Vec::<String>::new());
    }

    #[test]
    fn parses_adj_and_path_queries() {
        let w = sample_world();
        let cmd = |l: &str| parse_console_line(&w, l).unwrap();
        assert_eq!(cmd("adj"), ConsoleAction::Query(Query::Adj(None)));
        assert_eq!(
            cmd("adj 3"),
            ConsoleAction::Query(Query::Adj(Some(ProvinceId(3))))
        );
        assert_eq!(
            cmd("path 1 3"),
            ConsoleAction::Query(Query::Path {
                from: ProvinceId(1),
                to: ProvinceId(3),
                same_owner: false
            })
        );
        assert_eq!(
            cmd("PATH 1 3 Same_Owner"),
            ConsoleAction::Query(Query::Path {
                from: ProvinceId(1),
                to: ProvinceId(3),
                same_owner: true
            })
        );
        assert_eq!(cmd("path clear"), ConsoleAction::Query(Query::PathClear));
        assert_eq!(cmd("path CLEAR"), ConsoleAction::Query(Query::PathClear));
        assert!(help_text().contains("path <from_id> <to_id> [same_owner]"));
    }

    #[test]
    fn rejects_invalid_adj_and_path_args() {
        let w = sample_world();
        let err = |l: &str| parse_console_line(&w, l).unwrap_err();
        assert_eq!(err("adj 0"), ParseError::UnknownProvince(ProvinceId(0)));
        assert_eq!(err("adj 9"), ParseError::UnknownProvince(ProvinceId(9)));
        assert!(matches!(err("adj x"), ParseError::InvalidNumber { .. }));
        assert!(matches!(err("adj 1 2"), ParseError::TooManyArguments { .. }));
        assert!(matches!(err("path"), ParseError::MissingArgument { .. }));
        assert!(matches!(err("path 1"), ParseError::MissingArgument { .. }));
        assert_eq!(err("path 0 1"), ParseError::UnknownProvince(ProvinceId(0)));
        assert_eq!(err("path 1 9"), ParseError::UnknownProvince(ProvinceId(9)));
        assert!(matches!(err("path 1 2 foo"), ParseError::UnknownOption { .. }));
        assert!(matches!(err("path 1 2 same_owner x"), ParseError::TooManyArguments { .. }));
        assert!(matches!(err("path clear 1"), ParseError::TooManyArguments { .. }));
    }

    #[test]
    fn autocompletes_adj_and_path() {
        let w = sample_world();
        assert_eq!(autocomplete_candidates(&w, "a"), vec!["adj", "ai", "ally", "annex"]);
        assert_eq!(autocomplete_candidates(&w, "p"), vec!["path", "peace", "projects", "propose", "propose_ally"]);
        assert_eq!(
            autocomplete_candidates(&w, "adj "),
            vec!["adj 1", "adj 2", "adj 3"]
        );
        assert_eq!(autocomplete_candidates(&w, "adj 2"), vec!["adj 2"]);
        // path: 第 1 引数は clear + ID。
        assert_eq!(
            autocomplete_candidates(&w, "path "),
            vec!["path clear", "path 1", "path 2", "path 3"]
        );
        assert_eq!(autocomplete_candidates(&w, "path c"), vec!["path clear"]);
        assert_eq!(autocomplete_candidates(&w, "path 2"), vec!["path 2"]);
        // 第 2 引数は ID。
        assert_eq!(
            autocomplete_candidates(&w, "path 1 "),
            vec!["path 1 1", "path 1 2", "path 1 3"]
        );
        // 第 3 引数は same_owner。
        assert_eq!(
            autocomplete_candidates(&w, "path 1 3 "),
            vec!["path 1 3 same_owner"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "path 1 3 s"),
            vec!["path 1 3 same_owner"]
        );
        assert!(autocomplete_candidates(&w, "path 1 3 x").is_empty());
        assert!(autocomplete_candidates(&w, "path 1 3 same_owner ").is_empty());
        // clear の後は何も出さない。
        assert!(autocomplete_candidates(&w, "path clear ").is_empty());
    }

    #[test]
    fn parses_unit_and_war_commands() {
        let mut w = sample_world();
        w.apply_command(SimCommand::SpawnUnit {
            owner: RealmId(1),
            province: ProvinceId(1),
            unit_type: None,
        })
        .unwrap();
        let cmd = |w: &World, l: &str| parse_console_line(w, l).unwrap();
        assert_eq!(
            cmd(&w, "spawn aaa 2"),
            sim(SimCommand::SpawnUnit { owner: RealmId(1), province: ProvinceId(2), unit_type: None })
        );
        assert_eq!(
            cmd(&w, "MOVE 1 3"),
            sim(SimCommand::MoveUnit { unit: UnitId(1), to: ProvinceId(3) })
        );
        assert_eq!(cmd(&w, "stop 1"), sim(SimCommand::StopUnit { unit: UnitId(1) }));
        assert_eq!(cmd(&w, "disband 1"), sim(SimCommand::DisbandUnit { unit: UnitId(1) }));
        assert_eq!(
            cmd(&w, "war AAA bbb"),
            sim(SimCommand::DeclareWar { a: RealmId(1), b: RealmId(2) })
        );
        assert_eq!(
            cmd(&w, "peace BBB AAA"),
            sim(SimCommand::MakePeace { a: RealmId(2), b: RealmId(1), terms: Default::default() })
        );
        assert_eq!(cmd(&w, "units"), ConsoleAction::Query(Query::Units(None)));
        assert_eq!(
            cmd(&w, "units ccc"),
            ConsoleAction::Query(Query::Units(Some(RealmId(3))))
        );

        let err = |l: &str| parse_console_line(&w, l).unwrap_err();
        assert_eq!(err("move 9 1"), ParseError::UnknownUnit(UnitId(9)));
        assert_eq!(err("stop 0"), ParseError::UnknownUnit(UnitId(0)));
        assert!(matches!(err("move x 1"), ParseError::InvalidNumber { argument: "unit_id", .. }));
        assert!(matches!(err("move 1"), ParseError::MissingArgument { .. }));
        assert_eq!(err("move 1 0"), ParseError::UnknownProvince(ProvinceId(0)));
        assert_eq!(err("spawn AAA 9"), ParseError::UnknownProvince(ProvinceId(9)));
        assert_eq!(err("spawn ZZZ 1"), ParseError::UnknownRealmTag("ZZZ".into()));
        assert!(matches!(err("war AAA"), ParseError::MissingArgument { .. }));
        // M5b: 3 つ目は講和の条件 (`cede` / `white`)。それ以外は不明なオプション、4 つ以上は多すぎる。
        assert!(matches!(err("peace AAA BBB CCC"), ParseError::UnknownOption { .. }));
        assert!(matches!(err("peace AAA BBB cede x"), ParseError::TooManyArguments { .. }));
        assert!(matches!(err("disband 1 2"), ParseError::TooManyArguments { .. }));
        assert!(matches!(err("units AAA BBB"), ParseError::TooManyArguments { .. }));
        for c in ["spawn <TAG> <province_id>", "move <unit_id> <province_id>", "war <TAG> <TAG>", "units [TAG]"] {
            assert!(help_text().contains(c), "{c}");
        }
    }

    #[test]
    fn parses_battles_and_setstrength() {
        let mut w = sample_world();
        w.apply_command(SimCommand::SpawnUnit {
            owner: RealmId(1),
            province: ProvinceId(1),
            unit_type: None,
        })
        .unwrap();
        assert_eq!(parse_console_line(&w, "battles").unwrap(), ConsoleAction::Query(Query::Battles));
        assert!(matches!(
            parse_console_line(&w, "battles 1"),
            Err(ParseError::TooManyArguments { .. })
        ));
        assert_eq!(
            parse_console_line(&w, "setstrength 1 42.5").unwrap(),
            sim(SimCommand::SetStrength { unit: UnitId(1), strength: crate::Fixed::from_milli(42_500) })
        );
        assert_eq!(
            parse_console_line(&w, "set_strength 1 7").unwrap(),
            sim(SimCommand::SetStrength { unit: UnitId(1), strength: crate::Fixed::from_int(7) })
        );
        assert!(matches!(
            parse_console_line(&w, "setstrength 1 abc"),
            Err(ParseError::InvalidNumber { argument: "value", .. })
        ));
        assert!(matches!(
            parse_console_line(&w, "setstrength 1"),
            Err(ParseError::MissingArgument { .. })
        ));
        assert_eq!(parse_console_line(&w, "setstrength 9 1").unwrap_err(), ParseError::UnknownUnit(UnitId(9)));
        assert_eq!(autocomplete_candidates(&w, "setstrength "), vec!["setstrength 1"]);
        for c in ["battles", "setstrength <unit_id> <value>"] {
            assert!(help_text().contains(c), "{c}");
        }
    }

    #[test]
    fn parses_recruit_and_realms() {
        let w = sample_world();
        assert_eq!(
            parse_console_line(&w, "recruit aaa 2").unwrap(),
            sim(SimCommand::RecruitUnit { owner: RealmId(1), province: ProvinceId(2), unit_type: None })
        );
        assert_eq!(parse_console_line(&w, "realms").unwrap(), ConsoleAction::Query(Query::Realms));
        assert!(matches!(
            parse_console_line(&w, "realms AAA"),
            Err(ParseError::TooManyArguments { .. })
        ));
        assert!(matches!(
            parse_console_line(&w, "recruit AAA"),
            Err(ParseError::MissingArgument { .. })
        ));
        assert_eq!(
            parse_console_line(&w, "recruit ZZZ 1").unwrap_err(),
            ParseError::UnknownRealmTag("ZZZ".into())
        );
        assert_eq!(
            parse_console_line(&w, "recruit AAA 9").unwrap_err(),
            ParseError::UnknownProvince(ProvinceId(9))
        );
        assert_eq!(autocomplete_candidates(&w, "rec"), vec!["recruit"]);
        assert_eq!(autocomplete_candidates(&w, "recruit b"), vec!["recruit BBB"]);
        assert_eq!(
            autocomplete_candidates(&w, "recruit AAA "),
            vec!["recruit AAA 1", "recruit AAA 2", "recruit AAA 3"]
        );
        for c in ["recruit <TAG> <province_id>", "realms"] {
            assert!(help_text().contains(c), "{c}");
        }
    }

    #[test]
    fn parses_and_completes_ai_switch() {
        let w = sample_world();
        assert_eq!(
            parse_console_line(&w, "ai bbb on").unwrap(),
            sim(SimCommand::SetRealmAi { realm: RealmId(2), enabled: true })
        );
        for line in ["setai AAA OFF", "set_ai aaa false", "ai AAA 0"] {
            assert_eq!(
                parse_console_line(&w, line).unwrap(),
                sim(SimCommand::SetRealmAi { realm: RealmId(1), enabled: false }),
                "{line}"
            );
        }
        assert!(matches!(
            parse_console_line(&w, "ai AAA maybe"),
            Err(ParseError::UnknownOption { .. })
        ));
        assert!(matches!(parse_console_line(&w, "ai AAA"), Err(ParseError::MissingArgument { .. })));
        assert!(matches!(
            parse_console_line(&w, "ai AAA on x"),
            Err(ParseError::TooManyArguments { .. })
        ));
        assert_eq!(
            parse_console_line(&w, "ai ZZZ on").unwrap_err(),
            ParseError::UnknownRealmTag("ZZZ".into())
        );
        assert_eq!(autocomplete_candidates(&w, "ai c"), vec!["ai CCC"]);
        assert_eq!(autocomplete_candidates(&w, "ai AAA "), vec!["ai AAA off", "ai AAA on"]);
        assert_eq!(autocomplete_candidates(&w, "setai AAA on"), vec!["setai AAA on"]);
        assert!(help_text().contains("ai <TAG> <on|off>"));
    }

    #[test]
    fn autocompletes_unit_and_war_commands() {
        let mut w = sample_world();
        for p in [1, 2, 1] {
            w.apply_command(SimCommand::SpawnUnit {
                owner: RealmId(1),
                province: ProvinceId(p),
                unit_type: None,
            })
            .unwrap();
        }
        w.apply_command(SimCommand::DisbandUnit { unit: UnitId(2) }).unwrap();
        assert_eq!(autocomplete_candidates(&w, "move "), vec!["move 1", "move 3"]);
        assert_eq!(autocomplete_candidates(&w, "stop 3"), vec!["stop 3"]);
        assert_eq!(autocomplete_candidates(&w, "disband "), vec!["disband 1", "disband 3"]);
        assert_eq!(
            autocomplete_candidates(&w, "move 1 "),
            vec!["move 1 1", "move 1 2", "move 1 3"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "spawn "),
            vec!["spawn AAA", "spawn BBB", "spawn CCC"]
        );
        assert_eq!(
            autocomplete_candidates(&w, "spawn AAA "),
            vec!["spawn AAA 1", "spawn AAA 2", "spawn AAA 3"]
        );
        assert_eq!(autocomplete_candidates(&w, "war a"), vec!["war AAA"]);
        assert_eq!(autocomplete_candidates(&w, "peace AAA b"), vec!["peace AAA BBB"]);
        assert_eq!(autocomplete_candidates(&w, "units c"), vec!["units CCC"]);
        assert!(autocomplete_candidates(&w, "units AAA ").is_empty());
        assert!(autocomplete_candidates(&w, "stop 1 ").is_empty());
        assert_eq!(autocomplete_candidates(&w, "w"), vec!["war"]);
        assert_eq!(autocomplete_candidates(&w, "u"), vec!["unally", "units"]);
        assert_eq!(
            autocomplete_candidates(&w, "d"),
            vec!["decide", "decisions", "disband"]
        );
    }
}
