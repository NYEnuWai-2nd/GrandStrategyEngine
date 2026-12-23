//! ID 型・データ型・イベント・エラー型。

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::fixed::Fixed;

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

/// ユニット ID。`0` は欠番。採番は単調増加で、解散後も再利用しない。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UnitId(pub u32);

impl fmt::Display for UnitId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// 陸軍ユニット。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub id: UnitId,
    pub owner: RealmId,
    pub location: ProvinceId,
    pub movement: Option<Movement>,
    /// 兵力 (`0 < strength <= 種類の max_strength`。0 以下になったら壊滅して削除される)。
    pub strength: Fixed,
    /// M4d: 部隊の種類 (`World::catalog` の添字。種類が 1 つのシナリオでは常に 0)。
    pub unit_type: crate::catalog::UnitTypeId,
}

/// 戦闘 ID。`0` は欠番。採番は単調増加で、終了後も再利用しない。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BattleId(pub u32);

impl fmt::Display for BattleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// 進行中の戦闘 (1 プロヴィンスにつき最大 1 つ)。
///
/// 攻撃側は戦場の隣にいて戦場へ向かう移動中のユニット (移動は凍結され、自分のプロヴィンスに留まる)。
/// 防御側は戦場にいる、攻撃側と戦争中の陣営のユニット。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Battle {
    pub id: BattleId,
    /// 戦場 (防御側のいるプロヴィンス)。
    pub province: ProvinceId,
    /// 攻撃側ユニット (`UnitId` 昇順)。
    pub attackers: Vec<UnitId>,
    /// 防御側ユニット (`UnitId` 昇順)。
    pub defenders: Vec<UnitId>,
    /// 開始した tick。
    pub start_tick: u64,
}

/// 戦闘の陣営。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum BattleSide {
    Attacker,
    Defender,
}

impl BattleSide {
    pub fn as_str(self) -> &'static str {
        match self {
            BattleSide::Attacker => "attacker",
            BattleSide::Defender => "defender",
        }
    }
}

/// 移動中の状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Movement {
    /// 残りの経路 (現在地は含まない。先頭が次の行き先)。空にはならない。
    pub path: Vec<ProvinceId>,
    /// 次の辺に対する進捗 (辺コスト `AdjacencyEdge::cost` と同じ単位)。
    pub progress: Fixed,
}

/// 移動が途中で止められた理由 ([`WorldEvent::UnitMoveBlocked`])。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MoveBlockReason {
    /// 次のプロヴィンスに進入できない (陸地でない・中立国領・隣接が消えた等)。
    CannotEnter,
    /// 次のプロヴィンスに敵対 (戦争中の陣営の) ユニットがいる。
    HostileUnit,
}

impl MoveBlockReason {
    pub fn as_str(self) -> &'static str {
        match self {
            MoveBlockReason::CannotEnter => "cannot_enter",
            MoveBlockReason::HostileUnit => "hostile_unit",
        }
    }
}

/// 移動が取り消された理由 ([`WorldEvent::UnitMoveCancelled`])。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MoveCancelReason {
    /// `StopUnit`、または現在地への `MoveUnit`。
    Ordered,
    /// 戦争終了時に相手陣営の領内にいた。
    WarEnded,
    /// 宗主・併合による陣営の変化で、いた土地の占領が戦争中でない陣営間のものになり所有国へ戻った
    /// (占領の正規化。[`World::normalize_occupation`] 参照)。
    SideChanged,
}

impl MoveCancelReason {
    pub fn as_str(self) -> &'static str {
        match self {
            MoveCancelReason::Ordered => "ordered",
            MoveCancelReason::WarEnded => "war_ended",
            MoveCancelReason::SideChanged => "side_changed",
        }
    }
}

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

/// M7c-2: 修正値を付けたステートか県。M7d-2: 施設を置く場所。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModifierPlace {
    State(StateId),
    Province(ProvinceId),
}

impl ModifierPlace {
    pub(crate) fn key(self) -> crate::script::ScopeKey {
        match self {
            ModifierPlace::State(s) => crate::script::ScopeKey::State(s),
            ModifierPlace::Province(p) => crate::script::ScopeKey::Province(p),
        }
    }

    pub(crate) fn from_key(key: crate::script::ScopeKey) -> Option<Self> {
        match key {
            crate::script::ScopeKey::State(s) => Some(ModifierPlace::State(s)),
            crate::script::ScopeKey::Province(p) => Some(ModifierPlace::Province(p)),
            crate::script::ScopeKey::Global | crate::script::ScopeKey::Realm(_) => None,
        }
    }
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
    /// M5b: 県ごとの所有が変わった (割譲講和・併合で所有の上書きが移ったとき。[`crate::cession`])。
    /// ステート単位の所有の変更 (`SetOwner` / 併合) は `StateOwnerChanged` / `RealmAnnexed` で表し、
    /// このイベントは出さない。
    ProvinceOwnerChanged {
        province: ProvinceId,
        from: RealmId,
        to: RealmId,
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
    UnitSpawned {
        unit: UnitId,
        owner: RealmId,
        province: ProvinceId,
    },
    UnitDisbanded {
        unit: UnitId,
    },
    /// 講和・陣営の変化で、入れない土地 (戦争中でない他陣営の支配地) に取り残されたため、
    /// 最寄りの入れるプロヴィンスへ即座に移された (追放)。
    UnitExpelled {
        unit: UnitId,
        from: ProvinceId,
        to: ProvinceId,
    },
    /// `MoveUnit` で経路が設定された (`steps` = 残り経路のプロヴィンス数)。
    UnitMoveOrdered {
        unit: UnitId,
        to: ProvinceId,
        steps: usize,
    },
    UnitMoveCancelled {
        unit: UnitId,
        reason: MoveCancelReason,
    },
    /// tick 処理で 1 プロヴィンス進んだ。
    UnitMoved {
        unit: UnitId,
        from: ProvinceId,
        to: ProvinceId,
    },
    /// 経路の終点に着いた (`UnitMoved` の直後に発行)。
    UnitArrived {
        unit: UnitId,
        at: ProvinceId,
    },
    /// 次のプロヴィンスに入れず移動を中止した。
    UnitMoveBlocked {
        unit: UnitId,
        at: ProvinceId,
        next: ProvinceId,
        reason: MoveBlockReason,
    },
    /// 戦争開始 (`a < b` に正規化した最上位 Realm)。
    WarDeclared {
        a: RealmId,
        b: RealmId,
    },
    /// 戦争終了 (講和、または `SetParent` / `Annex` による自動終了)。
    WarEnded {
        a: RealmId,
        b: RealmId,
    },
    /// M7c-1: 講和が成立した (`MakePeace` の成功。割譲・占領の返還・追放の後、イベント列の最後)。
    /// `SetParent` / `Annex` / 降伏による自動終了では出ない。`on_peace` の発火元。
    PeaceConcluded {
        a: RealmId,
        b: RealmId,
        terms: crate::cession::PeaceTerms,
    },
    /// 戦闘が始まった (直後に参加ユニットの `UnitJoinedBattle` が続く)。
    BattleStarted {
        battle: BattleId,
        province: ProvinceId,
    },
    UnitJoinedBattle {
        battle: BattleId,
        unit: UnitId,
        side: BattleSide,
    },
    /// 命令 (攻撃側の `StopUnit` / 別の行き先への `MoveUnit`、防御側の戦場からの移動) や、
    /// 陣営・戦争状態の変化で戦闘から抜けた (壊滅・退却・解散では出さない)。
    UnitLeftBattle {
        battle: BattleId,
        unit: UnitId,
    },
    /// 戦闘で兵力が 0 以下になった、または退却先が無かったユニットが壊滅した (ユニットは削除済み)。
    UnitDestroyed {
        unit: UnitId,
        battle: BattleId,
    },
    /// 兵力が退却閾値を下回って戦闘から退却した。`from` は戦場。防御側は隣接プロヴィンス `to` へ移り、
    /// 攻撃側は自分のプロヴィンス (`to`) に留まって移動を取り消す。どちらも `movement = None`。
    UnitRetreated {
        unit: UnitId,
        from: ProvinceId,
        to: ProvinceId,
    },
    /// 戦闘終了。`winner` が `None` なのは講和・陣営の変化による終了 (損害なし) か、両陣営が同時にいなくなったとき。
    BattleEnded {
        battle: BattleId,
        province: ProvinceId,
        winner: Option<BattleSide>,
    },
    /// `RecruitUnit` で部隊を編成した (`cost` を `owner` の資源から支払った)。
    UnitRecruited {
        unit: UnitId,
        owner: RealmId,
        province: ProvinceId,
        cost: Fixed,
    },
    /// 勝敗が決まった (日次処理の最後。1 局に 1 回だけ発行され、[`World::match_outcome`](crate::World::match_outcome) に記録される)。
    MatchEnded {
        winner: Option<RealmId>,
        reason: MatchEndReason,
    },
    /// `SetRealmAi` で Realm の AI 担当が切り替わった (M4a Step 4)。変更なしのときは出さない。
    RealmAiChanged {
        realm: RealmId,
        enabled: bool,
    },
    /// AI (`realm` の日次判断) が出したコマンドが検証で拒否された (M4a Step 4)。AI の不具合の目印で、
    /// 通常は発生しない (テストで 0 件を確認する)。コマンドは捨てられ、状態は変わらない。
    AiCommandFailed {
        realm: RealmId,
        reason: String,
    },
    /// 陣営 (最上位 Realm) が脱落した (陸地 0 かつ部隊 0。M4a Step 7)。日次処理で初めて満たしたときに
    /// 陣営ごとに 1 回だけ出る ([`World::eliminated_realms`](crate::World::eliminated_realms))。
    RealmEliminated {
        realm: RealmId,
    },
    /// M4b-2: イベントが起きた (保留になった。`pending` は `ChooseEventOption` で使う ID)。
    EventFired {
        realm: RealmId,
        pending: u32,
        event: String,
    },
    /// M4b-2: イベントの選択肢が選ばれた (`timeout` = 期限切れで先頭を選んだ)。
    EventOptionChosen {
        realm: RealmId,
        pending: u32,
        event: String,
        option: u8,
        timeout: bool,
    },
    /// M4b-2: 決定が実行された。
    DecisionTaken {
        realm: RealmId,
        decision: String,
    },
    /// M5a: 修正値が陣営に付いた (`until_day` はこの日の日次処理で外れる。`None` = 無期限)。
    /// 同じ修正値が既に付いていたときは期限と出典を上書きして、このイベントを出す。
    ModifierAdded {
        realm: RealmId,
        modifier: String,
        until_day: Option<u64>,
    },
    /// M5a: 修正値が陣営から外れた (`expired` = 期限切れ。`false` は `remove_modifier`)。
    /// `lost` は外れる直前の効果 (対象・加算・倍率。式で決まる強さは、そのとき保持していた値)。
    ModifierRemoved {
        realm: RealmId,
        modifier: String,
        expired: bool,
        lost: Vec<(crate::modifiers::ModifierTarget, Fixed, Fixed)>,
    },
    /// M7c-2: ステートか県に修正値が付いた (`until_day` はこの日の日次処理で外れる。`None` = 無期限)。
    /// 条件つきの修正値 (`when`) の変化では出さない。
    PlaceModifierAdded {
        place: ModifierPlace,
        modifier: String,
        until_day: Option<u64>,
    },
    /// M7c-2: ステートか県から修正値が外れた (`expired` = 期限切れ。`false` は `remove_modifier`)。
    PlaceModifierRemoved {
        place: ModifierPlace,
        modifier: String,
        expired: bool,
    },
    /// M5a Step 4: 臨時首都が変わった (`from` / `to` の `None` = 臨時首都なし)。本来の首都を失った陣営に
    /// 臨時首都ができた・移った・本来の首都の奪還 (または全土の喪失) で無くなった。支配の変化の後、
    /// その `on_actions` より前に出る ([`crate::capitals`])。
    TemporaryCapitalChanged {
        realm: RealmId,
        from: Option<ProvinceId>,
        to: Option<ProvinceId>,
    },
    /// M4b-2: 効果・trigger の 1 つが失敗したので飛ばした (`source` は決定・イベントの id)。
    ScriptEffectFailed {
        realm: RealmId,
        source: String,
        reason: String,
    },
    /// M5b Step 2: `from` が AI 担当でない陣営 `to` に講和を提案した (最上位陣営)。`to` は
    /// `RespondPeace` で答える。`expires_day` (`GameClock::day_index`) の日次処理までに答えが無ければ
    /// `PeaceAnswered { reason: Expired }` で拒否になる ([`crate::peace`])。
    PeaceProposed {
        from: RealmId,
        to: RealmId,
        terms: crate::cession::PeaceTerms,
        expires_day: u64,
    },
    /// M5b Step 2: `to` が `from` の講和の提案に答えた (AI の受諾判定・プレイヤーの応答・期限切れ)。
    /// 受諾なら直後に講和のイベント (`WarEnded` …) が続く。`reason` は GUI で 1 行に訳すコード。
    PeaceAnswered {
        from: RealmId,
        to: RealmId,
        terms: crate::cession::PeaceTerms,
        accepted: bool,
        reason: crate::peace::PeaceReason,
    },
    /// M6: `from` が AI 担当でない陣営 `to` に同盟を提案した (最上位陣営)。`to` は `RespondAlliance` で答える。
    /// `expires_day` の日次処理までに答えが無ければ `AllianceAnswered { reason: Expired }` で拒否になる
    /// ([`crate::diplomacy`])。
    AllianceProposed {
        from: RealmId,
        to: RealmId,
        expires_day: u64,
    },
    /// M6: `to` が `from` の同盟の提案に答えた (AI の受諾判定・プレイヤーの応答・期限切れ・無効化)。
    /// 受諾なら直後に `AllianceFormed` が続く。
    AllianceAnswered {
        from: RealmId,
        to: RealmId,
        accepted: bool,
        reason: crate::diplomacy::AllianceReason,
    },
    /// M6: 同盟が成立した (`a < b` に正規化した最上位陣営)。
    AllianceFormed {
        a: RealmId,
        b: RealmId,
    },
    /// M6: 同盟が解消された (`a < b`、`by` は破棄した側。三角同盟の自動参戦による解消では参戦した側)。
    AllianceBroken {
        a: RealmId,
        b: RealmId,
        by: RealmId,
    },
    /// M6: 防衛同盟による参戦 (`defender` が `attacker` に宣戦された。直後に `WarDeclared` が続く)。
    AllianceCallToArms {
        ally: RealmId,
        defender: RealmId,
        attacker: RealmId,
    },
    /// M6: `realm` が `target` への包囲網に加わった。
    CoalitionJoined {
        realm: RealmId,
        target: RealmId,
    },
    /// M6: `realm` が `target` への包囲網から抜けた。
    CoalitionLeft {
        realm: RealmId,
        target: RealmId,
        reason: crate::diplomacy::CoalitionLeaveReason,
    },
    /// M6: `target` への包囲網が解散した (`LeaveCoalition`・`MakePeace`・日次維持で最後の加盟国が抜けた、
    /// または標的の支配率が解散比率を下回った。開発用 `FormAlliance` と無音掃除では出さない)。
    CoalitionDissolved {
        target: RealmId,
    },
    /// M6: 包囲網による参戦 (`defensive` = 標的 `target` (= `initiator`) が加盟国に宣戦した反撃。
    /// `false` = 加盟国 `initiator` が標的に宣戦した一斉参戦)。直後に `WarDeclared` が続く。
    CoalitionWarTriggered {
        member: RealmId,
        target: RealmId,
        initiator: RealmId,
        defensive: bool,
    },
    /// M7d-1: `realm` がプロジェクト (id) を始めた。
    ProjectStarted {
        realm: RealmId,
        project: String,
        target: crate::projects::ProjectTarget,
    },
    /// M7d-1: プロジェクトが完了した (直後に `on_complete` の効果のイベントが続く)。
    ProjectCompleted {
        realm: RealmId,
        project: String,
        target: crate::projects::ProjectTarget,
    },
    /// M7d-1: 進行中のプロジェクトが、完了せずに消えた (`on_cancel` を実行するときは、直後にその効果のイベントが続く)。
    ProjectCancelled {
        realm: RealmId,
        project: String,
        target: crate::projects::ProjectTarget,
        reason: crate::projects::ProjectCancelReason,
    },
    /// M7d-2: 県かステートの施設のレベルが変わった (プロジェクトの完了か、効果 `change_building`)。
    BuildingChanged {
        place: ModifierPlace,
        building: String,
        from: u32,
        to: u32,
    },
}

/// 決着の理由 ([`WorldEvent::MatchEnded`] / [`MatchOutcome`])。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchEndReason {
    /// 陸地の支配率が `rules.victory_land_ratio` 以上になった。
    LandControl,
    /// 脱落していない最上位陣営が 1 つだけ残った (脱落 = 陸地 0 かつ部隊 0)。
    Elimination,
    /// `rules.max_days` に達した (支配率が最も高い陣営の勝ち、同率は `RealmId` の小さい方)。
    TimeLimit,
}

impl MatchEndReason {
    /// 文字列表現 (`snake_case`。CLI・セーブの JSON と同じ)。
    pub fn as_str(self) -> &'static str {
        match self {
            MatchEndReason::LandControl => "land_control",
            MatchEndReason::Elimination => "elimination",
            MatchEndReason::TimeLimit => "time_limit",
        }
    }
}

/// 決着の記録 ([`World::match_outcome`](crate::World::match_outcome))。決まった後は上書きしない。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchOutcome {
    /// 勝者 (最上位 Realm)。最上位 Realm が 1 つも無いときだけ `None`。
    pub winner: Option<RealmId>,
    pub reason: MatchEndReason,
    /// 決着した tick。
    pub tick: u64,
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
    #[error("scenario.json: display.{key} {value:?} は不正です ({expected}) / invalid display value")]
    InvalidScenarioDisplay {
        key: &'static str,
        value: String,
        expected: &'static str,
    },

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
    #[error("adjacencies.json: {from} - {to} の through プロヴィンス {through} は存在する海・湖プロヴィンスではありません / invalid through province (must be sea or lake)")]
    InvalidAdjacencyThrough { from: u16, to: u16, through: u16 },

    #[error("units.json: #{index} の owner `{tag}` は realms.json に未定義です / unknown unit owner tag")]
    UnknownUnitOwner { index: usize, tag: String },
    #[error("units.json: #{index} の province {province} は未定義です / unknown unit province")]
    UnknownUnitProvince { index: usize, province: u16 },
    #[error("units.json: #{index} の province {province} は種別 `{kind}` のため配置できません (陸地のみ) / units can only be placed on land", kind = .kind.as_str())]
    NonLandUnitProvince {
        index: usize,
        province: u16,
        kind: ProvinceKind,
    },
    #[error("scenario.json: rules.unit_speed {value} は正の値が必要です / unit_speed must be positive")]
    InvalidUnitSpeed { value: Fixed },
    #[error("scenario.json: rules.{key} {value} は不正です ({expected}) / invalid rule value")]
    InvalidRule {
        key: &'static str,
        value: String,
        expected: &'static str,
    },
    #[error("units.json: #{index} の strength {value} は 0 より大きく unit_max_strength {max} 以下が必要です / invalid unit strength")]
    InvalidUnitStrength { index: usize, value: Fixed, max: Fixed },
    #[error("realms.json: `{tag}` の stockpile {value} は不正です ({expected}) / invalid realm stockpile")]
    InvalidRealmStockpile {
        tag: String,
        value: Fixed,
        expected: &'static str,
    },
    #[error("scenario.json: ai_profiles.{profile} は不正です: {reason} / invalid AI profile")]
    InvalidAiProfile { profile: String, reason: String },
    #[error("realms.json: `{tag}` の ai_profile `{profile}` は scenario.json の ai_profiles にありません / unknown AI profile")]
    UnknownAiProfile { tag: String, profile: String },
    #[error("`{file}`: 変数と式の定義に誤りがあります / invalid variables and formulas ({} 件):\n{}", .errors.len(), .errors.join("\n"))]
    Script { file: String, errors: Vec<String> },
    #[error("`{file}`: {reason} / invalid rule data")]
    Catalog { file: String, reason: String },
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
    #[error("ユニット {0} は存在しません / unknown unit")]
    UnknownUnit(UnitId),
    #[error("ユニット ID を使い切りました / unit ids exhausted")]
    UnitIdsExhausted,
    #[error("ユニット {unit} はプロヴィンス {to} へ移動できません (経路なし) / no path")]
    NoPath { unit: UnitId, to: ProvinceId },
    #[error("国 {a} と国 {b} は同じ陣営です / realms belong to the same top realm")]
    SameSide { a: RealmId, b: RealmId },
    #[error("国 {a} と国 {b} は既に戦争中です / already at war")]
    AlreadyAtWar { a: RealmId, b: RealmId },
    #[error("国 {a} と国 {b} は戦争中ではありません / not at war")]
    NotAtWar { a: RealmId, b: RealmId },
    /// M5b: 講和した陣営どうしは停戦の期限 (`until_day` = `GameClock::day_index`。この日から宣戦できる) まで宣戦できない。
    #[error("国 {a} と国 {b} は停戦中です (日 {until_day} まで) / truce until day {until_day}")]
    Truce { a: RealmId, b: RealmId, until_day: u64 },
    /// M5b Step 2: 同じ陣営の組に答えを待っている講和の提案がある。
    #[error("国 {from} から国 {to} への講和の提案が答えを待っています / a peace proposal is already pending")]
    PeaceProposalPending { from: RealmId, to: RealmId },
    /// M5b Step 2: 答える講和の提案が無い (期限切れ・戦争の終了を含む)。
    #[error("国 {from} から国 {to} への講和の提案はありません / no pending peace proposal")]
    NoPeaceProposal { from: RealmId, to: RealmId },
    #[error("兵力 {value} は 0 より大きく {max} 以下が必要です / strength out of range")]
    InvalidStrength { value: Fixed, max: Fixed },
    #[error("このシナリオでは部隊編成 (資源の仕組み) が無効です / recruiting is disabled (no resource rules)")]
    RecruitDisabled,
    #[error("プロヴィンス {province} は国 {realm} が支配していません / province is not controlled by the realm")]
    ProvinceNotControlled { province: ProvinceId, realm: RealmId },
    #[error("プロヴィンス {province} は国 {realm} の領土ではありません (占領地では編成できません) / province is not owned by the realm (occupied land)")]
    ProvinceNotOwned { province: ProvinceId, realm: RealmId },
    #[error("プロヴィンス {0} では戦闘中です / a battle is in progress in the province")]
    BattleInProgress(ProvinceId),
    #[error("国 {realm} の資源が足りません (必要 {need} / 保有 {have}) / insufficient stockpile")]
    InsufficientStockpile { realm: RealmId, need: Fixed, have: Fixed },
    /// M4b-1: 変数への代入の誤り (未宣言・readonly・型・範囲・式の誤り)。
    #[error("{0}")]
    Script(String),
    /// M4d: `unit_types.json` に無い部隊の種類。
    #[error("部隊の種類 `{0}` はありません / unknown unit type")]
    UnknownUnitType(String),
    /// M4d: 既定の資源以外の資源が足りない。
    #[error("国 {realm} の資源 `{resource}` が足りません (必要 {need} / 保有 {have}) / insufficient resource")]
    InsufficientResource {
        realm: RealmId,
        resource: String,
        need: Fixed,
        have: Fixed,
    },
    /// M4b-2: `events.json` に無い決定。
    #[error("決定 `{0}` はありません / unknown decision")]
    UnknownDecision(String),
    /// M4b-2: 決定を今は実行できない (`reason` に理由)。
    #[error("決定 `{decision}` は実行できません: {reason} / decision unavailable")]
    DecisionUnavailable { decision: String, reason: String },
    /// M7d-1: `projects.json` に無いプロジェクト。
    #[error("プロジェクト `{0}` はありません / unknown project")]
    UnknownProject(String),
    /// M7d-1: プロジェクトを今は始められない (`reason` に理由)。
    #[error("プロジェクト `{project}` は始められません: {reason} / project unavailable")]
    ProjectUnavailable { project: String, reason: String },
    /// M7d-1: その対象では進めていないプロジェクトをやめようとした。
    #[error("プロジェクト `{0}` は、この対象では進めていません / project not in progress")]
    ProjectNotActive(String),
    /// M4b-2: 保留中のイベントの ID が無い (解決済みを含む)。
    #[error("保留中のイベント {0} はありません / unknown pending event")]
    UnknownPendingEvent(u32),
    /// M4b-2: 保留中のイベントは別の陣営のもの。
    #[error("保留中のイベント {pending} は国 {realm} のものではありません / pending event belongs to another realm")]
    PendingEventNotOwned { pending: u32, realm: RealmId },
    /// M4b-2: 選択肢の番号が範囲の外。
    #[error("保留中のイベント {pending} に選択肢 {option} はありません / unknown event option")]
    UnknownEventOption { pending: u32, option: u8 },
    /// M6: `rules.diplomacy` が無いシナリオでは外交コマンドを使えない。
    #[error("このシナリオでは外交 (同盟・包囲網) が無効です / diplomacy is disabled")]
    DiplomacyDisabled,
    /// M6: 同盟国には宣戦できない (先に同盟を破棄する)。
    #[error("国 {a} と国 {b} は同盟国です / realms are allied")]
    Allied { a: RealmId, b: RealmId },
    #[error("国 {a} と国 {b} は同盟していません / realms are not allied")]
    NotAllied { a: RealmId, b: RealmId },
    #[error("国 {a} と国 {b} は既に同盟しています / already allied")]
    AlreadyAllied { a: RealmId, b: RealmId },
    #[error("国 {realm} の同盟は上限 {max} に達しています / alliance limit reached")]
    AllianceLimitReached { realm: RealmId, max: u8 },
    #[error("国 {a} から国 {b} への同盟の提案が答えを待っています / an alliance proposal is already pending")]
    AllianceProposalPending { a: RealmId, b: RealmId },
    #[error("国 {from} から国 {to} への同盟の提案はありません / no pending alliance proposal")]
    NoAllianceProposal { from: RealmId, to: RealmId },
    #[error("国 {a} と国 {b} は日 {until_day} まで同盟を提案できません / alliance cooldown until day {until_day}")]
    AllianceCooldown { a: RealmId, b: RealmId, until_day: u64 },
    #[error("国 {0} は脱落しています / realm is eliminated")]
    RealmEliminated(RealmId),
    #[error("国 {realm} は国 {target} への包囲網に加われません: {reason} / not eligible for the coalition")]
    CoalitionIneligible { realm: RealmId, target: RealmId, reason: String },
    #[error("国 {realm} は既に国 {target} への包囲網に加わっています / already in a coalition")]
    AlreadyInCoalition { realm: RealmId, target: RealmId },
    #[error("国 {realm} は国 {target} への包囲網に加わっていません / not in the coalition")]
    NotInCoalition { realm: RealmId, target: RealmId },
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
    #[error("ユニット {0} は存在しません / unknown unit")]
    UnknownUnit(UnitId),
    #[error("国タグ `{0}` は存在しません / unknown realm tag")]
    UnknownRealmTag(String),
    #[error("`{command}`: 不明なオプション `{option}` です / unknown option")]
    UnknownOption { command: String, option: String },
    #[error("部隊の種類 `{0}` はありません / unknown unit type")]
    UnknownUnitType(String),
}
