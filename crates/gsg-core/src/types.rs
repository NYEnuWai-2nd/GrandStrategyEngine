//! ID 型・データ型・イベント・エラー型。

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

macro_rules! define_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub struct $name(pub u16);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

define_id!(
    /// プロヴィンス ID。`0` は海域/未定義として予約。
    ProvinceId
);
define_id!(
    /// ステート ID。`0` は海域ダミーステートとして予約。
    StateId
);
define_id!(
    /// 政治主体 (Realm: 国家・傀儡国・属国・封臣など) の ID。`0` は無所属(`NONE`)として予約。
    RealmId
);

/// マップ表示モード。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MapMode {
    /// 所有国の色で塗り分け。
    #[default]
    Country,
    /// ステートごとの色。
    State,
    /// プロヴィンス固有色。
    Province,
}

impl MapMode {
    /// コンソール等で使う小文字名。
    pub fn as_str(self) -> &'static str {
        match self {
            MapMode::Country => "country",
            MapMode::State => "state",
            MapMode::Province => "province",
        }
    }
}

/// プロヴィンスの地理種別。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvinceKind {
    #[default]
    Land,
    Sea,
    Lake,
    Impassable,
}

impl ProvinceKind {
    /// データ・コンソール表示用の小文字名。
    pub fn as_str(self) -> &'static str {
        match self {
            ProvinceKind::Land => "land",
            ProvinceKind::Sea => "sea",
            ProvinceKind::Lake => "lake",
            ProvinceKind::Impassable => "impassable",
        }
    }

    /// 海域・湖沼 (海色描画・所有者なし・陸軍通行不可) か。
    pub fn is_water(self) -> bool {
        matches!(self, ProvinceKind::Sea | ProvinceKind::Lake)
    }

    /// 陸軍ユニットが進入可能か (`Land` のみ)。
    pub fn is_land_passable(self) -> bool {
        self == ProvinceKind::Land
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Province {
    pub id: ProvinceId,
    pub name: String,
    pub rgb: [u8; 3],
    #[serde(default)]
    pub kind: ProvinceKind,
    pub state_id: Option<StateId>,
    /// 現在の占領国 (未占領時は所有国と同じ。陸地以外は常に `None`)。
    pub controller: Option<RealmId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub id: StateId,
    pub name: String,
    pub owner: RealmId,
    pub color: [u8; 3],
    /// このステートに属するプロヴィンス(`provinces.json` の `state_id` から自動構築)。
    pub provinces: Vec<ProvinceId>,
}

/// 政治主体。`parent` で宗主・属国・封臣などの従属関係だけを表す (地理区画の State / Province とは別)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Realm {
    pub id: RealmId,
    pub tag: String,
    pub name: String,
    pub color: [u8; 3],
    /// 宗主 Realm (`None` = 独立)。ロード時と `SetParent` で自己参照・循環・未定義を排除する。
    pub parent: Option<RealmId>,
}

/// ワールド状態の変化通知。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorldEvent {
    StateOwnerChanged {
        state: StateId,
        old_owner: RealmId,
        new_owner: RealmId,
    },
    ProvinceControllerChanged {
        province: ProvinceId,
        old_controller: RealmId,
        new_controller: RealmId,
    },
    /// `SetParent` による宗主の変更。
    RealmParentChanged {
        realm: RealmId,
        old_parent: Option<RealmId>,
        new_parent: Option<RealmId>,
    },
    RealmAnnexed {
        target: RealmId,
        by: RealmId,
        states_transferred: usize,
        provinces_transferred: usize,
    },
    WorldReloaded,
    /// `World::step` / `World::step_n` 適用後の現在ティック。
    TickAdvanced {
        tick: u64,
    },
    /// 日付が 1 日進んだ (新しい日付)。
    DayChanged {
        year: i32,
        month: u8,
        day: u8,
    },
    /// 月が替わった (新しい年月、`DayChanged` の直後に発行)。
    MonthChanged {
        year: i32,
        month: u8,
    },
}

/// `[r, g, b]` を `#RRGGBB` 形式にする。
pub fn format_rgb_hex(rgb: &[u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

/// データ読み込み・検証エラー。
#[derive(Debug, Error)]
pub enum LoadError {
    #[error("ファイルを読み込めません / cannot read `{file}`: {source}")]
    Io {
        file: String,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "JSON 解析エラー / JSON error in `{file}` (行 line {line}, 列 column {column}): {message}"
    )]
    Json {
        file: String,
        line: usize,
        column: usize,
        message: String,
    },
    #[error("PNG のデコードに失敗 / cannot decode `{file}`: {message}")]
    Image { file: String, message: String },
    #[error(
        "`{file}` は 8bit RGB PNG ではありません / not an 8-bit RGB PNG (検出 found: {found})"
    )]
    UnsupportedImageFormat { file: String, found: String },
    #[error("`{file}` の画像サイズが不正です / invalid image size {width}x{height}")]
    InvalidImageSize {
        file: String,
        width: u32,
        height: u32,
    },
    #[error("{kind} の数が多すぎます / too many {kind}: {count} (最大 max 65535)")]
    TooManyEntries { kind: &'static str, count: usize },

    #[error("realms.json: #{index} のタグが空です / empty realm tag")]
    EmptyRealmTag { index: usize },
    #[error("realms.json: タグ `NONE` は予約済みです / tag `NONE` is reserved")]
    ReservedRealmTag,
    #[error("realms.json: タグ `{tag}` が重複しています / duplicate realm tag")]
    DuplicateRealmTag { tag: String },
    #[error("realms.json: `{tag}` の parent `{parent}` は realms.json に未定義です / unknown parent tag")]
    UnknownRealmParent { tag: String, parent: String },
    #[error("realms.json: `{tag}` が自分自身を parent にしています / realm is its own parent")]
    SelfParent { tag: String },
    #[error("realms.json: parent が循環しています ({cycle}) / parent cycle")]
    RealmParentCycle { cycle: String },

    #[error("scenario.json: 暦・開始日時が不正です / invalid calendar: {reason}")]
    InvalidScenarioCalendar { reason: String },

    #[error("states.json: id 0 は海域用に予約されています / state id 0 is reserved")]
    ZeroStateId,
    #[error("states.json: id {0} が重複しています / duplicate state id")]
    DuplicateStateId(u16),
    #[error("states.json: id {0} が欠番です (1..=N の連番が必要) / missing state id")]
    MissingStateId(u16),
    #[error("states.json: ステート {state} の owner `{tag}` は realms.json に未定義です / unknown owner tag")]
    UnknownStateOwner { state: u16, tag: String },

    #[error("provinces.json: id 0 は海域用に予約されています / province id 0 is reserved")]
    ZeroProvinceId,
    #[error("provinces.json: id {0} が重複しています / duplicate province id")]
    DuplicateProvinceId(u16),
    #[error("provinces.json: id {0} が欠番です (1..=M の連番が必要) / missing province id")]
    MissingProvinceId(u16),
    #[error("provinces.json: 陸地プロヴィンス {province} に state_id がありません / land province requires state_id")]
    MissingProvinceState { province: u16 },
    #[error("provinces.json: 種別 `{kind}` のプロヴィンス {province} に state_id は指定できません / non-land province cannot have state_id", kind = .kind.as_str())]
    UnexpectedProvinceState { province: u16, kind: ProvinceKind },
    #[error("provinces.json: 種別 `{kind}` のプロヴィンス {province} に controller は指定できません / non-land province cannot have controller", kind = .kind.as_str())]
    UnexpectedProvinceController { province: u16, kind: ProvinceKind },
    #[error("provinces.json: プロヴィンス {province} の state_id {state_id} は states.json に未定義です / unknown state_id")]
    UnknownProvinceState { province: u16, state_id: u16 },
    #[error("provinces.json: プロヴィンス {province} の controller `{tag}` は realms.json に未定義です / unknown controller tag")]
    UnknownProvinceController { province: u16, tag: String },
    #[error("provinces.json: プロヴィンス {first} と {second} の rgb {} が重複しています / duplicate province rgb", format_rgb_hex(.rgb))]
    DuplicateProvinceRgb {
        rgb: [u8; 3],
        first: u16,
        second: u16,
    },
    #[error("provinces.json: プロヴィンス {province} の rgb {} は sea_rgb と同じです / province rgb equals sea_rgb", format_rgb_hex(.rgb))]
    ProvinceRgbIsSea { province: u16, rgb: [u8; 3] },

    #[error("japan_provinces.png: 座標 ({x}, {y}) に未定義の色 {} があります (アンチエイリアス混入?) / unknown map color", format_rgb_hex(.rgb))]
    UnknownMapColor { x: u32, y: u32, rgb: [u8; 3] },

    #[error("adjacencies.json: プロヴィンス {from} - {to} のいずれかが 0 または未定義です / unknown or reserved province id in adjacency")]
    UnknownAdjacencyProvince { from: u16, to: u16 },
    #[error("adjacencies.json: プロヴィンス {province} が自分自身に接続されています / self adjacency")]
    SelfAdjacency { province: u16 },
    #[error("adjacencies.json: {from} - {to} の cost_multiplier {multiplier} は不正です (有限の正数が必要) / invalid cost multiplier")]
    InvalidAdjacencyMultiplier { from: u16, to: u16, multiplier: f64 },
    #[error("adjacencies.json: {from} - {to} の接続が重複しています / duplicate adjacency")]
    DuplicateAdjacency { from: u16, to: u16 },
}

/// コマンド適用エラー。
#[derive(Debug, Error)]
pub enum CommandError {
    #[error("StateId(0) は海域ダミーステートのため指定できません / state 0 is reserved")]
    ReservedState,
    #[error("ProvinceId(0) は海域のため指定できません / province 0 is reserved")]
    ReservedProvince,
    #[error("RealmId(0) (NONE) は指定できません / realm 0 (NONE) is not allowed here")]
    ReservedRealm,
    #[error("ステート {0} は存在しません / unknown state")]
    UnknownState(StateId),
    #[error("プロヴィンス {0} は存在しません / unknown province")]
    UnknownProvince(ProvinceId),
    #[error("プロヴィンス {province} は種別 `{kind}` のため占領国を変更できません / non-land province", kind = .kind.as_str())]
    NonLandProvince {
        province: ProvinceId,
        kind: ProvinceKind,
    },
    #[error("ステート {0} に陸地プロヴィンスがないため所有国を変更できません / state has no land provinces")]
    NonLandState(StateId),
    #[error("国 {0} は存在しません / unknown realm")]
    UnknownRealm(RealmId),
    #[error("併合対象と併合国が同じです (国 {0}) / target and annexer are the same realm")]
    SameRealm(RealmId),
    #[error("国 {0} を自分自身の parent にはできません / realm cannot be its own parent")]
    SelfParent(RealmId),
    #[error("国 {parent} を国 {realm} の parent にすると循環します / parent cycle")]
    ParentCycle { realm: RealmId, parent: RealmId },
    #[error("ティック数 {requested} が大きすぎます (最大 {max}) / tick count too large")]
    TickCountTooLarge { requested: u32, max: u32 },
}

/// コンソール入力のパースエラー。
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ParseError {
    #[error("入力が空です / empty input")]
    Empty,
    #[error("未知のコマンド `{command}` です。`help` で一覧を表示 / unknown command")]
    UnknownCommand { command: String },
    #[error("`{command}`: 引数 <{argument}> が不足しています / missing argument")]
    MissingArgument {
        command: String,
        argument: &'static str,
    },
    #[error("`{command}`: 余分な引数があります ({extra} 個) / too many arguments")]
    TooManyArguments { command: String, extra: usize },
    #[error("`{command}`: <{argument}> に数値以外が指定されました: `{value}` / invalid number")]
    InvalidNumber {
        command: String,
        argument: &'static str,
        value: String,
    },
    #[error("ステート {0} は存在しません / unknown state")]
    UnknownState(StateId),
    #[error("プロヴィンス {0} は存在しません / unknown province")]
    UnknownProvince(ProvinceId),
    #[error("国タグ `{0}` は存在しません / unknown realm tag")]
    UnknownRealmTag(String),
    #[error("`{command}`: 不明なオプション `{option}` です / unknown option")]
    UnknownOption { command: String, option: String },
}
