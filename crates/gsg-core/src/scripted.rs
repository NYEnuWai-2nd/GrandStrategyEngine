//! M4b-2: イベントとディシジョン (宣言的な Trigger / Effect) と AI の選択重み。
//!
//! # データ
//! 任意のファイル `data/events.json` ([`EVENTS_FILE`]) に書く。無いシナリオでは何も起きず、
//! `data_hash`・`state_hash`・セーブの形は変わらない。
//!
//! - `decisions`: 陣営 (最上位 Realm) が自分の判断で実行する決定。`visible`・`available` (bool の式)・
//!   `cost` (資源)・`cooldown_days`・`once`・`effects`・`ai_weight` (fixed の式)。
//! - `events`: 日次処理で `trigger` (bool の式) を満たした陣営に起きる出来事。`chance_permille`・
//!   `once`・`cooldown_days`・`timeout_days`・`options` (選択肢。それぞれ `effects` と `ai_weight`)。
//!   `trigger` を書かないイベントは効果の `fire_event` からだけ起きる。
//! - `scripted_effects`: 名前を付けた効果の列 (`{"effect":"call","name":...}` で呼ぶ。循環はロード時にエラー)。
//! - `on_actions` (M5a): 決まった出来事のたびに走る効果の列 (下の「`on_actions`」)。
//! - `ai_conditions`: AI の条件つきの判断。`default` か AI 方針の名前ごとに、宣戦 (`declare_war`) と
//!   編成 (`recruit`) を許す条件 (bool の式) を書く。偽の日は AI はその行動をしない。
//!
//! 式はすべて M4b-1 の式で、評価するときは対象の陣営が `realm` (と `this`) に束縛される。
//! ロード時に型を検査し、誤りは `LoadError::Script` で返す (`gsg-cli validate` も同じ)。
//!
//! # 効果 (`effects` の 1 要素。`"effect"` で種類を選ぶ)
//! - `add_resource` {`resource` (省略時は既定の資源), `amount`}: 資源を増減する (0 未満と上限を超えた分は切る)。
//! - `set_variable` {`variable`, `value`}: `readwrite` のカスタム変数を書き換える。realm と global はどこでも、
//!   (M7c-1) province と state は県・ステートが束縛されている場所 (`every`・`best`・`with` の中と、州を束縛する
//!   `on_actions`) だけ (ロード時に検査)。realm スコープの書く先は束縛し直した後の `realm`。
//! - `reinforce_units` {`amount`}: 陣営の戦闘中でない部隊の兵力を `amount` ずつ戻す (種類の上限まで)。
//! - `spawn_units` {`unit_type`, `count`}: 陣営が持つ (所有して支配している) 戦闘のない陸のプロヴィンスの
//!   うち ID の最も小さいところに部隊を置く。無ければ支配しているだけのところ、それも無ければ失敗。
//! - `declare_war` / `make_peace` {`target`}: realm の式の相手と宣戦・講和する (検証は `SimCommand` と同じ)。
//!   `make_peace` は任意の `terms` (`white` 既定 / `cede_occupied` で割譲講和。M5b) を取る。
//! - `fire_event` {`event`}: イベントを起こす (trigger・once・cooldown は見ない)。
//! - `add_modifier` {`id`, `days` (省略時は無期限)} / `remove_modifier` {`id`} (M5a): 陣営に
//!   `modifiers.json` の修正値を付ける・外す ([`crate::modifiers`])。付け直すと期限を更新する。
//!   (M7c-2) 付ける先は修正値の `scope` で決まり、ステートと県の修正値は、束縛中のステート・県に付ける
//!   (束縛されていない場所ではロードエラー)。
//! - `if` {`limit`, `then`, `else`}・`call` {`name`}。
//!
//! ## 対象を変える効果 (M7c-1)
//! - `with` {`realm`?, `province`?, `state`?, `effects`}: 書いたもの (1 つ以上) を式の値に束縛し直して実行する。
//!   値が none か存在しない実体なら失敗。
//! - `every` {`over`, `limit`?, `effects`}: `over` (`realms` / `provinces` / `states`。式の集計と同じ集合) の要素の
//!   うち `limit` を満たすものすべてに、要素を束縛して ID 昇順に実行する。
//! - `best` {`over`, `limit`?, `score`, `effects`}: `score` が最大の 1 つ (同点は ID が最小) に実行する。無ければ何もしない。
//!
//! 対象は `limit`・`score` をすべての要素で評価してから決める (実行中の変化で増減しない)。評価の失敗は全体の失敗。
//! 1 回の実行 (決定 1 回・イベントの選択肢 1 回・`on_actions` の陣営 1 つ) で、調べた要素と実行した効果の合計が
//! [`MAX_EFFECT_OPS`] を超えたら打ち切り、失敗を 1 回だけ出す。
//!
//! ## コマンドを呼ぶ効果 (M7c-1)
//! 同名の [`SimCommand`](crate::SimCommand) を作って `apply_command_without_on_actions` で適用する (`on_actions` は
//! 呼び出し元がまとめて走らせる)。`set_state_owner` {`state`?, `owner`?} / `set_province_controller`
//! {`province`?, `controller`?} (省略は束縛中の実体と `realm`)・`annex` {`target`}・`set_parent` {`parent`}
//! (none で独立)・`propose_peace` {`target`, `terms`?}・`form_alliance` / `propose_alliance` / `break_alliance` /
//! `join_coalition` / `leave_coalition` {`target`}。
//!
//! ## 束縛名 (M7c-1)
//! `root` は効果の列を始めた陣営 (`realm` が変わっても変わらない。`events.json` のすべての式で使える)。
//! `other` は戦争・講和の相手 (`on_war_declared` と `on_peace` の中だけ)。
//!
//! 効果の 1 つが失敗しても (式の評価の失敗・範囲外・コマンドの検証で拒否)、それだけを飛ばして
//! [`WorldEvent::ScriptEffectFailed`] を出し、残りの効果は続ける (決定論的)。失敗と `on_actions` の
//! 発火は診断 ([`crate::diagnostics`]) にも残る。
//!
//! # `on_actions` (M5a)
//! 各項目は効果の列で、`realm` (と `this`) は次の陣営に束縛される。決着後は走らない。
//! - `on_startup`: ロード時に、脱落していない最上位陣営ごとに ID 昇順 (`data_hash` の計算の後)。
//! - `on_monthly`: 毎月 1 日の日次処理 (AI の後、イベントの前) に、同じ順で陣営ごと。
//! - `on_war_declared`: 宣戦の両者に、正規化した順 (ID の小さい方 → 大きい方)。
//! - `on_province_controller_changed`: 旧支配者 → 新支配者の順 (無主と同じ陣営は飛ばす)。`province` と
//!   `this` に州を束縛する。旧・新は `province.controller == realm` で見分けられる。
//! - `on_realm_eliminated`: 脱落した陣営。
//! - `on_province_owner_changed` (M5b): 県ごとの所有の変化 (割譲講和など、`ProvinceOwnerChanged`) で、
//!   旧所有者 → 新所有者の順。`province` と `this` に州を束縛する。旧・新は `province.owner == realm` で見分ける。
//! - `on_peace` (M7c-1): 講和の成立 ([`WorldEvent::PeaceConcluded`]。`MakePeace` の成功だけで、自動終了では出ない)
//!   で `a` → `b` の順。相手を `other` に束縛する。`on_war_declared` も相手を `other` に束縛する。
//!
//! 発火は tick の処理の後・日次処理の後・コマンドの適用の後に、出たイベントの順に幅優先で行う
//! (AI のコマンドは日次処理の後にまとめて)。効果が出したイベントによる連鎖は
//! `MAX_ON_ACTION_DEPTH` (8) 世代までで、超えた分は効果の失敗として残す。
//!
//! # 日次の順序 (`run_daily` の最後、AI の後。決着後は何もしない)
//! 1. 発火: 脱落していない最上位陣営を ID 昇順、イベントを宣言順に見て、保留中でなく、once・cooldown を
//!    満たし、`trigger` が真なら乱数を 1 回引き (`chance_permille`)、当たれば保留にする
//!    ([`WorldEvent::EventFired`])。
//! 2. 解決: この時点の保留を ID 昇順に見て、AI の陣営は `ai_weight` が最大の選択肢 (同じなら先の方) を
//!    選ぶ。プレイヤーの陣営は `timeout_days` を過ぎたら先頭の選択肢を選ぶ。効果の中で起きたイベントは翌日に回る。
//! 3. AI の決定: AI の最上位陣営を ID 昇順に、実行できる決定のうち `ai_weight` が最大で 0 より大きいもの
//!    (同じなら先の方) を 1 日 1 つだけ実行する。
//!
//! AI の選んだ理由は `--dump-ai` ([`crate::ai::AiTraceEntry::choices`]) に出る。
//!
//! # 決定論
//! 動的状態 (決定の最後の使用日・イベントの最後の発火日・保留中のイベント・保留の採番) は `state_hash`
//! (`events.json` があるときだけ足す節) と `WorldSave` の対象。

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::catalog::{is_valid_id, ResourceId, UnitTypeId};
use crate::fixed::Fixed;
use crate::script::{
    Access, Bindings, Compiler, EvalError, Expr, RealmCounts, ScopeKey, ScopeKind, Value, ValueType,
};
use crate::types::{CommandError, ModifierPlace, ProvinceKind, RealmId, WorldEvent};
use crate::world::World;

/// イベント・ディシジョンの定義ファイル (アセットからの相対パス)。
pub const EVENTS_FILE: &str = "data/events.json";

/// 効果の入れ子 (`if`・`call`) の深さの上限。
pub const MAX_EFFECT_DEPTH: u32 = 16;
/// 決定・イベントの数の上限。
pub const MAX_ENTRIES: usize = 4096;
/// イベントの選択肢の数の上限。
pub const MAX_OPTIONS: usize = 16;
/// 1 つの効果で置ける部隊の数の上限。
pub const MAX_SPAWN_COUNT: u32 = 64;
/// 保留中のイベントの数の上限 (超えたら新しい発火を捨てる)。
pub const MAX_PENDING: usize = 1024;
/// M5a: `on_actions` が出したイベントに続けて `on_actions` を走らせる世代の上限。
pub const MAX_ON_ACTION_DEPTH: usize = 8;

// ---- ファイルの形 ----

/// `data/events.json` の中身。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsFile {
    #[serde(default)]
    pub scripted_effects: BTreeMap<String, Vec<EffectDef>>,
    #[serde(default)]
    pub decisions: Vec<DecisionDef>,
    #[serde(default)]
    pub events: Vec<EventDef>,
    /// `default` か AI 方針の名前 → 条件。
    #[serde(default)]
    pub ai_conditions: BTreeMap<String, AiConditionsDef>,
    /// M5a: 決まった出来事で走る効果の列 (無ければ書かないので、既存の `data_hash` は変わらない)。
    #[serde(default, skip_serializing_if = "OnActionsDef::is_empty")]
    pub on_actions: OnActionsDef,
}

/// M5a: `events.json` の `on_actions` 節 (それぞれ効果の列。スコープはモジュール説明を参照)。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnActionsDef {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_startup: Vec<EffectDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_monthly: Vec<EffectDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_war_declared: Vec<EffectDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_province_controller_changed: Vec<EffectDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_realm_eliminated: Vec<EffectDef>,
    /// M5b: 県ごとの所有が変わった (`ProvinceOwnerChanged`)。旧所有者 → 新所有者、州を束縛。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_province_owner_changed: Vec<EffectDef>,
    /// M7c-1: 講和が成立した (`PeaceConcluded`)。`a` → `b` の順に、相手を `other` に束縛。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_peace: Vec<EffectDef>,
}

impl OnActionsDef {
    pub fn is_empty(&self) -> bool {
        OnAction::ALL.iter().all(|&a| self.get(a).is_empty())
    }

    pub fn get(&self, action: OnAction) -> &[EffectDef] {
        match action {
            OnAction::Startup => &self.on_startup,
            OnAction::Monthly => &self.on_monthly,
            OnAction::WarDeclared => &self.on_war_declared,
            OnAction::ProvinceControllerChanged => &self.on_province_controller_changed,
            OnAction::RealmEliminated => &self.on_realm_eliminated,
            OnAction::ProvinceOwnerChanged => &self.on_province_owner_changed,
            OnAction::Peace => &self.on_peace,
        }
    }
}

/// M5a: `on_actions` の種類。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OnAction {
    Startup,
    Monthly,
    WarDeclared,
    ProvinceControllerChanged,
    RealmEliminated,
    /// M5b
    ProvinceOwnerChanged,
    /// M7c-1
    Peace,
}

impl OnAction {
    pub const ALL: [OnAction; 7] = [
        OnAction::Startup,
        OnAction::Monthly,
        OnAction::WarDeclared,
        OnAction::ProvinceControllerChanged,
        OnAction::RealmEliminated,
        OnAction::ProvinceOwnerChanged,
        OnAction::Peace,
    ];

    /// JSON での名前 (`on_startup` など)。
    pub const fn name(self) -> &'static str {
        match self {
            OnAction::Startup => "on_startup",
            OnAction::Monthly => "on_monthly",
            OnAction::WarDeclared => "on_war_declared",
            OnAction::ProvinceControllerChanged => "on_province_controller_changed",
            OnAction::RealmEliminated => "on_realm_eliminated",
            OnAction::ProvinceOwnerChanged => "on_province_owner_changed",
            OnAction::Peace => "on_peace",
        }
    }

    /// 州 (`province`・`this`) も束縛するか。
    pub const fn binds_province(self) -> bool {
        matches!(
            self,
            OnAction::ProvinceControllerChanged | OnAction::ProvinceOwnerChanged
        )
    }

    /// M7c-1: 相手 (`other`) も束縛するか。
    pub const fn binds_other(self) -> bool {
        matches!(self, OnAction::WarDeclared | OnAction::Peace)
    }
}

/// 費用 (数なら既定の資源、表なら資源の id ごと)。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CostDef {
    Main(Fixed),
    PerResource(BTreeMap<String, Fixed>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionDef {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub desc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<CostDef>,
    #[serde(default)]
    pub cooldown_days: u32,
    #[serde(default)]
    pub once: bool,
    #[serde(default)]
    pub effects: Vec<EffectDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_weight: Option<String>,
    #[serde(default)]
    pub ai_weight_by_profile: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventDef {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub desc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    #[serde(default = "default_chance")]
    pub chance_permille: u32,
    #[serde(default = "default_true")]
    pub once: bool,
    #[serde(default)]
    pub cooldown_days: u32,
    #[serde(default = "default_timeout")]
    pub timeout_days: u32,
    pub options: Vec<EventOptionDef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventOptionDef {
    pub name: String,
    #[serde(default)]
    pub effects: Vec<EffectDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_weight: Option<String>,
    #[serde(default)]
    pub ai_weight_by_profile: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiConditionsDef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declare_war: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recruit: Option<String>,
}

fn default_chance() -> u32 {
    1000
}
fn default_true() -> bool {
    true
}
fn default_timeout() -> u32 {
    30
}
fn default_count() -> u32 {
    1
}

/// 効果 1 つの書き方。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case", deny_unknown_fields)]
pub enum EffectDef {
    AddResource {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resource: Option<String>,
        amount: String,
    },
    SetVariable {
        variable: String,
        value: String,
    },
    ReinforceUnits {
        amount: String,
    },
    SpawnUnits {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit_type: Option<String>,
        #[serde(default = "default_count")]
        count: u32,
    },
    DeclareWar {
        target: String,
    },
    /// M5b: `terms` (省略時 `white`) に `cede_occupied` で割譲講和。
    MakePeace {
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terms: Option<crate::cession::PeaceTerms>,
    },
    FireEvent {
        event: String,
    },
    If {
        limit: String,
        #[serde(default)]
        then: Vec<EffectDef>,
        #[serde(default, rename = "else")]
        otherwise: Vec<EffectDef>,
    },
    Call {
        name: String,
    },
    /// M5a: 修正値を陣営 (`realm`) に付ける (`days` を省略すると無期限)。
    AddModifier {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        days: Option<u32>,
    },
    /// M5a: 修正値を陣営 (`realm`) から外す (付いていなければ何もしない)。
    RemoveModifier {
        id: String,
    },
    /// M7d-2: 束縛中の県かステートで、施設のレベルを `by` だけ増減する (0・`max_level`・枠で止まる)。
    ChangeBuilding {
        id: String,
        by: crate::stats::StrengthDef,
    },
    /// M7c-1: `realm`・`province`・`state` のうち書いたものを式の値に束縛し直して `effects` を実行する。
    With {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        realm: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        province: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
        #[serde(default)]
        effects: Vec<EffectDef>,
    },
    /// M7c-1: `over` の要素のうち `limit` を満たすものすべてに `effects` を実行する (ID 昇順)。
    Every {
        over: Over,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<String>,
        #[serde(default)]
        effects: Vec<EffectDef>,
    },
    /// M7c-1: `limit` を満たす要素のうち `score` が最大のもの 1 つ (同点は ID が最小) に `effects` を実行する。
    Best {
        over: Over,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<String>,
        score: String,
        #[serde(default)]
        effects: Vec<EffectDef>,
    },
    /// M7c-1: `SimCommand::SetOwner` (省略時は束縛中のステートと `realm`)。
    SetStateOwner {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<String>,
    },
    /// M7c-1: `SimCommand::SetController` (省略時は束縛中の県と `realm`)。
    SetProvinceController {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        province: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        controller: Option<String>,
    },
    /// M7c-1: `SimCommand::Annex` (`realm` が `target` を併合する)。
    Annex {
        target: String,
    },
    /// M7c-1: `SimCommand::SetParent` (`realm` の宗主を `parent` にする。`none` で独立)。
    SetParent {
        parent: String,
    },
    /// M7c-1: `SimCommand::ProposePeace` (`realm` から `target` へ)。
    ProposePeace {
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terms: Option<crate::cession::PeaceTerms>,
    },
    /// M7c-1: `SimCommand::FormAlliance` (受諾判定を飛ばして同盟を結ぶ)。
    FormAlliance {
        target: String,
    },
    /// M7c-1: `SimCommand::ProposeAlliance`。
    ProposeAlliance {
        target: String,
    },
    /// M7c-1: `SimCommand::BreakAlliance`。
    BreakAlliance {
        target: String,
    },
    /// M7c-1: `SimCommand::JoinCoalition` (`target` への包囲網に加わる)。
    JoinCoalition {
        target: String,
    },
    /// M7c-1: `SimCommand::LeaveCoalition`。
    LeaveCoalition {
        target: String,
    },
}

/// M7c-1: `every`・`best` で回す集合 (式の集計と同じ要素)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Over {
    Realms,
    Provinces,
    States,
}

impl Over {
    fn scope(self) -> ScopeKind {
        match self {
            Over::Realms => ScopeKind::Realm,
            Over::Provinces => ScopeKind::Province,
            Over::States => ScopeKind::State,
        }
    }
}

// ---- 検証済みの形 ----

#[derive(Clone, Debug)]
pub(crate) enum Effect {
    AddResource {
        resource: ResourceId,
        amount: Expr,
    },
    SetVariable {
        var: u32,
        /// 書く先のスコープ (束縛中の実体。`Global` は持ち主なし)。
        scope: ScopeKind,
        value: Expr,
    },
    ReinforceUnits {
        amount: Expr,
    },
    SpawnUnits {
        unit_type: UnitTypeId,
        count: u32,
    },
    DeclareWar {
        target: Expr,
    },
    MakePeace {
        target: Expr,
        terms: crate::cession::PeaceTerms,
    },
    FireEvent {
        event: u16,
    },
    If {
        limit: Expr,
        then: Vec<Effect>,
        otherwise: Vec<Effect>,
    },
    Call {
        effect: u16,
    },
    AddModifier {
        modifier: u16,
        days: Option<u32>,
    },
    RemoveModifier {
        modifier: u16,
    },
    ChangeBuilding {
        building: u16,
        by: crate::projects::Amount,
    },
    With {
        realm: Option<Expr>,
        province: Option<Expr>,
        state: Option<Expr>,
        effects: Vec<Effect>,
    },
    Every {
        over: Over,
        limit: Option<Expr>,
        effects: Vec<Effect>,
    },
    Best {
        over: Over,
        limit: Option<Expr>,
        score: Expr,
        effects: Vec<Effect>,
    },
    Command(CommandEffect),
}

/// M7c-1: `SimCommand` を作る効果 (式は実行時に評価する。`None` は束縛から取る)。
#[derive(Clone, Debug)]
pub(crate) enum CommandEffect {
    SetStateOwner {
        state: Option<Expr>,
        owner: Option<Expr>,
    },
    SetProvinceController {
        province: Option<Expr>,
        controller: Option<Expr>,
    },
    Annex {
        target: Expr,
    },
    SetParent {
        parent: Expr,
    },
    ProposePeace {
        target: Expr,
        terms: crate::cession::PeaceTerms,
    },
    /// `realm` と相手 1 つを取るもの。
    Pair {
        kind: PairCommand,
        target: Expr,
    },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum PairCommand {
    FormAlliance,
    ProposeAlliance,
    BreakAlliance,
    JoinCoalition,
    LeaveCoalition,
}

/// M7c-1: 1 回の実行 (決定 1 回・イベントの選択肢 1 回・`on_actions` の陣営 1 つ) で扱う、調べた要素と
/// 実行した効果の合計の上限。
pub const MAX_EFFECT_OPS: u32 = 200_000;

/// M7c-1: 1 回の実行の残り ([`MAX_EFFECT_OPS`])。
pub(crate) struct EffectBudget {
    left: u32,
    /// 使い切って失敗を出した (以後の効果は黙って飛ばす)。
    exhausted: bool,
}

impl EffectBudget {
    pub(crate) fn new() -> Self {
        Self {
            left: MAX_EFFECT_OPS,
            exhausted: false,
        }
    }

    fn spend(&mut self, n: usize) -> Result<(), String> {
        let n = u32::try_from(n).unwrap_or(u32::MAX);
        if self.exhausted || n > self.left {
            self.left = 0;
            self.exhausted = true;
            return Err(format!(
                "1 回の実行で扱える対象と効果の数 ({MAX_EFFECT_OPS}) を超えたので打ち切りました"
            ));
        }
        self.left -= n;
        Ok(())
    }
}

/// AI の選択重み (既定の式と、AI 方針ごとの上書き)。
#[derive(Clone, Debug, Default)]
pub(crate) struct Weight {
    base: Option<Expr>,
    by_profile: BTreeMap<String, Expr>,
}

/// 決定 (検証済み)。
#[derive(Clone, Debug)]
pub struct Decision {
    pub id: String,
    pub name: String,
    pub desc: String,
    /// 資源の添字ごとの費用。
    pub cost: Vec<Fixed>,
    pub cooldown_days: u32,
    pub once: bool,
    pub(crate) visible: Option<Expr>,
    pub(crate) available: Option<Expr>,
    pub(crate) effects: Vec<Effect>,
    pub(crate) weight: Weight,
}

/// イベント (検証済み)。
#[derive(Clone, Debug)]
pub struct ScriptedEvent {
    pub id: String,
    pub title: String,
    pub desc: String,
    pub chance_permille: u32,
    pub once: bool,
    pub cooldown_days: u32,
    pub timeout_days: u32,
    pub options: Vec<EventOption>,
    pub(crate) trigger: Option<Expr>,
}

/// イベントの選択肢 (検証済み)。
#[derive(Clone, Debug)]
pub struct EventOption {
    pub name: String,
    pub(crate) effects: Vec<Effect>,
    pub(crate) weight: Weight,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct AiConditions {
    pub declare_war: Option<Expr>,
    pub recruit: Option<Expr>,
}

/// イベント・ディシジョンの静的データ (`data/events.json`)。
#[derive(Clone, Debug, Default)]
pub struct Scripted {
    /// ファイルがあったか。
    pub(crate) present: bool,
    /// `data_hash` に書く正規の並び (ファイルの内容を JSON にしたもの)。
    pub(crate) canonical: Vec<u8>,
    pub(crate) effects: Vec<(String, Vec<Effect>)>,
    pub decisions: Vec<Decision>,
    pub events: Vec<ScriptedEvent>,
    pub(crate) ai_conditions: BTreeMap<String, AiConditions>,
    /// M5a: `on_actions` (添字は [`OnAction`] の順)。
    pub(crate) on_actions: [Vec<Effect>; 7],
}

impl Scripted {
    pub fn is_present(&self) -> bool {
        self.present
    }

    /// M5a: `on_actions` の効果の列があるか。
    pub fn has_on_action(&self, action: OnAction) -> bool {
        !self.on_actions[action as usize].is_empty()
    }

    /// 戦争・支配・脱落の出来事で走る `on_actions` が 1 つでもあるか (無ければイベント列を見ない)。
    fn has_event_on_actions(&self) -> bool {
        self.has_on_action(OnAction::WarDeclared)
            || self.has_on_action(OnAction::ProvinceControllerChanged)
            || self.has_on_action(OnAction::RealmEliminated)
            || self.has_on_action(OnAction::ProvinceOwnerChanged)
            || self.has_on_action(OnAction::Peace)
    }

    pub fn decision_index(&self, id: &str) -> Option<usize> {
        self.decisions.iter().position(|d| d.id == id)
    }

    pub fn event_index(&self, id: &str) -> Option<usize> {
        self.events.iter().position(|e| e.id == id)
    }
}

/// 保留中のイベント (動的状態)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PendingEvent {
    /// 採番した ID (`ChooseEventOption` の `pending`)。
    pub id: u32,
    pub realm: RealmId,
    /// `Scripted::events` の添字。
    pub event: u16,
    /// 起きた日 (`GameClock::day_index`)。
    pub day: u64,
}

/// AI の決定・選択肢の検討 (`--dump-ai`)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiChoiceTrace {
    /// `"decision"` か `"event"`。
    pub kind: &'static str,
    /// 決定ならその日に検討した決定の全体 (`"decisions"`)、イベントならイベントの id。
    pub id: String,
    pub candidates: Vec<AiChoiceCandidate>,
    pub chosen: Option<String>,
}

/// 候補 1 つ。`usable == false` は実行できない決定 (`reason` に理由)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiChoiceCandidate {
    pub id: String,
    pub weight: Option<Fixed>,
    pub usable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

// ---- ロード ----

/// M7c-1: 型付けの時点で束縛されている実体 (`realm` と `root` は常に束縛)。
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct CompileScope {
    pub province: bool,
    pub state: bool,
    pub other: bool,
}

impl CompileScope {
    fn bindings(self) -> Bindings {
        Bindings {
            realm: Some(RealmId(0)),
            root: Some(RealmId(0)),
            province: self.province.then_some(crate::types::ProvinceId(0)),
            state: self.state.then_some(crate::types::StateId(0)),
            other: self.other.then_some(RealmId(0)),
            ..Bindings::default()
        }
    }

    fn with(self, kind: ScopeKind) -> Self {
        let mut s = self;
        match kind {
            ScopeKind::Province => s.province = true,
            ScopeKind::State => s.state = true,
            _ => {}
        }
        s
    }
}

/// 式と効果の型付け (`events.json` と M7d-1 の `projects.json` で共通)。
pub(crate) struct Ctx<'a> {
    world: &'a World,
    /// 今の型付けで束縛されている実体 (M5a: 州を束縛する on_actions、M7c-1: `with`・`every`・`best`)。
    pub scope: CompileScope,
    profiles: BTreeSet<String>,
    effect_names: BTreeMap<String, u16>,
    event_ids: BTreeMap<String, u16>,
    pub errors: Vec<String>,
}

impl<'a> Ctx<'a> {
    /// M7d-1: 読み込み済みの `events.json` の `scripted_effects` とイベントを参照する型付け。
    pub(crate) fn for_loaded(world: &'a World) -> Self {
        let data = &world.scripted;
        Ctx {
            world,
            scope: CompileScope::default(),
            profiles: profile_names(world),
            effect_names: data.effects.iter().enumerate().map(|(i, (name, _))| (name.clone(), i as u16)).collect(),
            event_ids: data.events.iter().enumerate().map(|(i, e)| (e.id.clone(), i as u16)).collect(),
            errors: Vec::new(),
        }
    }

    pub(crate) fn expr(&mut self, at: &str, src: &str, want: ValueType) -> Option<Expr> {
        let world = self.world;
        let tag = |t: &str| world.realm_by_tag(t);
        let c = Compiler {
            script: &world.script,
            tag: &tag,
        };
        let compiled = c.compile_with(src, self.scope.bindings());
        match compiled {
            Ok(e) if e.ty() == want => Some(e),
            Ok(e) => {
                self.errors.push(format!(
                    "{at}: {want} 型の式が要りますが、`{src}` は {} 型です",
                    e.ty()
                ));
                None
            }
            Err(e) => {
                self.errors.push(format!("{at}: `{src}`: {e}"));
                None
            }
        }
    }

    pub(crate) fn weight(
        &mut self,
        at: &str,
        base: &Option<String>,
        by: &BTreeMap<String, String>,
    ) -> Weight {
        let mut w = Weight::default();
        if let Some(src) = base {
            w.base = self.expr(&format!("{at}.ai_weight"), src, ValueType::Fixed);
        }
        for (name, src) in by {
            if !self.profiles.contains(name) {
                self.errors.push(format!(
                    "{at}.ai_weight_by_profile: AI 方針 `{name}` は scenario.json の ai_profiles にありません"
                ));
                continue;
            }
            if let Some(e) = self.expr(
                &format!("{at}.ai_weight_by_profile.{name}"),
                src,
                ValueType::Fixed,
            ) {
                w.by_profile.insert(name.clone(), e);
            }
        }
        w
    }

    pub(crate) fn effects(&mut self, at: &str, defs: &[EffectDef], depth: u32) -> Vec<Effect> {
        if depth > MAX_EFFECT_DEPTH {
            self.errors.push(format!(
                "{at}: if の入れ子が深すぎます (最大 {MAX_EFFECT_DEPTH})"
            ));
            return Vec::new();
        }
        let mut out = Vec::new();
        for (i, d) in defs.iter().enumerate() {
            let at = format!("{at}[{i}]");
            if let Some(e) = self.effect(&at, d, depth) {
                out.push(e);
            }
        }
        out
    }

    fn effect(&mut self, at: &str, d: &EffectDef, depth: u32) -> Option<Effect> {
        let world = self.world;
        match d {
            EffectDef::AddResource { resource, amount } => {
                let resource = match resource {
                    None => ResourceId(0),
                    Some(id) => match world.catalog.resource_by_id(id) {
                        Some(r) => r,
                        None => {
                            self.errors
                                .push(format!("{at}: 資源 `{id}` は resources.json にありません"));
                            return None;
                        }
                    },
                };
                if !world.resources_enabled() {
                    self.errors.push(format!(
                        "{at}: add_resource はこのシナリオでは使えません (資源の仕組みが無効)"
                    ));
                    return None;
                }
                let amount = self.expr(&format!("{at}.amount"), amount, ValueType::Fixed)?;
                Some(Effect::AddResource { resource, amount })
            }
            EffectDef::SetVariable { variable, value } => {
                let Some(var) = world.script.variable_index(variable) else {
                    self.errors.push(format!(
                        "{at}: カスタム変数 `{variable}` は variables.json で宣言されていません"
                    ));
                    return None;
                };
                let decl = &world.script.variables()[var as usize];
                if decl.access != Access::Readwrite {
                    self.errors.push(format!(
                        "{at}: `{variable}` は readwrite ではないので効果で書き換えられません"
                    ));
                    return None;
                }
                let scope = decl.scope;
                let bound = match scope {
                    ScopeKind::Global | ScopeKind::Realm => true,
                    ScopeKind::Province => self.scope.province,
                    ScopeKind::State => self.scope.state,
                    ScopeKind::Unit => false,
                };
                if !bound {
                    self.errors.push(format!(
                        "{at}: `{variable}` は {0} スコープですが、ここでは {0} が束縛されていません (every・best・with の中で書いてください)",
                        scope.name()
                    ));
                    return None;
                }
                let ty = decl.ty;
                let value = self.expr(&format!("{at}.value"), value, ty)?;
                Some(Effect::SetVariable { var, scope, value })
            }
            EffectDef::ReinforceUnits { amount } => {
                let amount = self.expr(&format!("{at}.amount"), amount, ValueType::Fixed)?;
                Some(Effect::ReinforceUnits { amount })
            }
            EffectDef::SpawnUnits { unit_type, count } => {
                let unit_type = match unit_type {
                    None => UnitTypeId(0),
                    Some(id) => match world.catalog.unit_type_by_id(id) {
                        Some(t) => t,
                        None => {
                            self.errors.push(format!(
                                "{at}: 部隊の種類 `{id}` は unit_types.json にありません"
                            ));
                            return None;
                        }
                    },
                };
                if *count == 0 || *count > MAX_SPAWN_COUNT {
                    self.errors.push(format!(
                        "{at}: count は 1 以上 {MAX_SPAWN_COUNT} 以下です ({count})"
                    ));
                    return None;
                }
                Some(Effect::SpawnUnits {
                    unit_type,
                    count: *count,
                })
            }
            EffectDef::DeclareWar { target } => {
                let target = self.expr(&format!("{at}.target"), target, ValueType::Realm)?;
                Some(Effect::DeclareWar { target })
            }
            EffectDef::MakePeace { target, terms } => {
                let target = self.expr(&format!("{at}.target"), target, ValueType::Realm)?;
                Some(Effect::MakePeace {
                    target,
                    terms: terms.unwrap_or_default(),
                })
            }
            EffectDef::FireEvent { event } => match self.event_ids.get(event) {
                Some(&event) => Some(Effect::FireEvent { event }),
                None => {
                    self.errors
                        .push(format!("{at}: イベント `{event}` はありません"));
                    None
                }
            },
            EffectDef::If {
                limit,
                then,
                otherwise,
            } => {
                let limit = self.expr(&format!("{at}.limit"), limit, ValueType::Bool);
                let then = self.effects(&format!("{at}.then"), then, depth + 1);
                let otherwise = self.effects(&format!("{at}.else"), otherwise, depth + 1);
                Some(Effect::If {
                    limit: limit?,
                    then,
                    otherwise,
                })
            }
            EffectDef::Call { name } => match self.effect_names.get(name) {
                Some(&effect) => Some(Effect::Call { effect }),
                None => {
                    self.errors
                        .push(format!("{at}: scripted_effects に `{name}` はありません"));
                    None
                }
            },
            EffectDef::AddModifier { id, days } => {
                let modifier = self.modifier(at, id)?;
                if let Some(d) = days {
                    if *d == 0 || *d > crate::modifiers::MAX_MODIFIER_DAYS {
                        self.errors.push(format!(
                            "{at}: days は 1 以上 {} 以下です ({d})",
                            crate::modifiers::MAX_MODIFIER_DAYS
                        ));
                        return None;
                    }
                }
                Some(Effect::AddModifier {
                    modifier,
                    days: *days,
                })
            }
            EffectDef::RemoveModifier { id } => {
                let modifier = self.modifier(at, id)?;
                Some(Effect::RemoveModifier { modifier })
            }
            EffectDef::ChangeBuilding { id, by } => {
                let building = self.building(at, id)?;
                let by = crate::projects::amount(self, &format!("{at}.by"), by)?;
                Some(Effect::ChangeBuilding { building, by })
            }
            EffectDef::With {
                realm,
                province,
                state,
                effects,
            } => {
                if realm.is_none() && province.is_none() && state.is_none() {
                    self.errors.push(format!(
                        "{at}: with には realm・province・state のどれか 1 つ以上が要ります"
                    ));
                    return None;
                }
                let r = self.opt_expr(at, "realm", realm, ValueType::Realm);
                let p = self.opt_expr(at, "province", province, ValueType::Province);
                let st = self.opt_expr(at, "state", state, ValueType::State);
                let outer = self.scope;
                if province.is_some() {
                    self.scope = self.scope.with(ScopeKind::Province);
                }
                if state.is_some() {
                    self.scope = self.scope.with(ScopeKind::State);
                }
                let body = self.effects(&format!("{at}.effects"), effects, depth + 1);
                self.scope = outer;
                Some(Effect::With {
                    realm: r?,
                    province: p?,
                    state: st?,
                    effects: body,
                })
            }
            EffectDef::Every {
                over,
                limit,
                effects,
            } => {
                let outer = self.scope;
                self.scope = self.scope.with(over.scope());
                let limit = limit
                    .as_ref()
                    .map(|src| self.expr(&format!("{at}.limit"), src, ValueType::Bool).ok_or(()));
                let body = self.effects(&format!("{at}.effects"), effects, depth + 1);
                self.scope = outer;
                Some(Effect::Every {
                    over: *over,
                    limit: limit.transpose().ok()?,
                    effects: body,
                })
            }
            EffectDef::Best {
                over,
                limit,
                score,
                effects,
            } => {
                let outer = self.scope;
                self.scope = self.scope.with(over.scope());
                let limit = limit
                    .as_ref()
                    .map(|src| self.expr(&format!("{at}.limit"), src, ValueType::Bool).ok_or(()));
                let score = self.expr(&format!("{at}.score"), score, ValueType::Fixed);
                let body = self.effects(&format!("{at}.effects"), effects, depth + 1);
                self.scope = outer;
                Some(Effect::Best {
                    over: *over,
                    limit: limit.transpose().ok()?,
                    score: score?,
                    effects: body,
                })
            }
            EffectDef::SetStateOwner { state, owner } => {
                if state.is_none() && !self.scope.state {
                    self.errors.push(format!(
                        "{at}: state を省略できるのはステートが束縛されている場所 (every・best・with の中) だけです"
                    ));
                    return None;
                }
                let state = self.opt_expr(at, "state", state, ValueType::State)?;
                let owner = self.opt_expr(at, "owner", owner, ValueType::Realm)?;
                Some(Effect::Command(CommandEffect::SetStateOwner { state, owner }))
            }
            EffectDef::SetProvinceController {
                province,
                controller,
            } => {
                if province.is_none() && !self.scope.province {
                    self.errors.push(format!(
                        "{at}: province を省略できるのは県が束縛されている場所 (every・best・with の中) だけです"
                    ));
                    return None;
                }
                let province = self.opt_expr(at, "province", province, ValueType::Province)?;
                let controller = self.opt_expr(at, "controller", controller, ValueType::Realm)?;
                Some(Effect::Command(CommandEffect::SetProvinceController {
                    province,
                    controller,
                }))
            }
            EffectDef::Annex { target } => {
                let target = self.expr(&format!("{at}.target"), target, ValueType::Realm)?;
                Some(Effect::Command(CommandEffect::Annex { target }))
            }
            EffectDef::SetParent { parent } => {
                let parent = self.expr(&format!("{at}.parent"), parent, ValueType::Realm)?;
                Some(Effect::Command(CommandEffect::SetParent { parent }))
            }
            EffectDef::ProposePeace { target, terms } => {
                let target = self.expr(&format!("{at}.target"), target, ValueType::Realm)?;
                Some(Effect::Command(CommandEffect::ProposePeace {
                    target,
                    terms: terms.unwrap_or_default(),
                }))
            }
            EffectDef::FormAlliance { target } => self.pair(at, PairCommand::FormAlliance, target),
            EffectDef::ProposeAlliance { target } => {
                self.pair(at, PairCommand::ProposeAlliance, target)
            }
            EffectDef::BreakAlliance { target } => self.pair(at, PairCommand::BreakAlliance, target),
            EffectDef::JoinCoalition { target } => self.pair(at, PairCommand::JoinCoalition, target),
            EffectDef::LeaveCoalition { target } => {
                self.pair(at, PairCommand::LeaveCoalition, target)
            }
        }
    }

    /// 省略できる式の欄 (`Some(None)` は省略、`None` は型付けの失敗)。
    fn opt_expr(
        &mut self,
        at: &str,
        name: &str,
        src: &Option<String>,
        ty: ValueType,
    ) -> Option<Option<Expr>> {
        match src {
            None => Some(None),
            Some(src) => self.expr(&format!("{at}.{name}"), src, ty).map(Some),
        }
    }

    fn pair(&mut self, at: &str, kind: PairCommand, target: &str) -> Option<Effect> {
        let target = self.expr(&format!("{at}.target"), target, ValueType::Realm)?;
        Some(Effect::Command(CommandEffect::Pair { kind, target }))
    }

    /// M7d-2: 増減する施設の番号 (置く場所が束縛されていなければエラー)。
    fn building(&mut self, at: &str, id: &str) -> Option<u16> {
        let data = &self.world.buildings;
        let Some(b) = data.index(id) else {
            self.errors.push(format!("{at}: 施設 `{id}` は buildings.json にありません"));
            return None;
        };
        let scope = data.buildings()[b].scope;
        let bound = if scope == ScopeKind::State { self.scope.state } else { self.scope.province };
        if !bound {
            self.errors.push(format!(
                "{at}: 施設 `{id}` は {0} に置くものですが、ここでは {0} が束縛されていません (every・best・with の中で書いてください)",
                scope.name()
            ));
            return None;
        }
        Some(b as u16)
    }

    /// 付け外しする修正値の番号 (`when` を持つものと、付ける先が束縛されていないものはエラー)。
    fn modifier(&mut self, at: &str, id: &str) -> Option<u16> {
        let Some(m) = self.world.modifiers.index(id) else {
            self.errors.push(format!(
                "{at}: 修正値 `{id}` は modifiers.json にありません"
            ));
            return None;
        };
        let md = self.world.modifiers.get(m)?;
        if md.when.is_some() {
            self.errors.push(format!(
                "{at}: 修正値 `{id}` は when を持つので付け外しできません (条件を満たす所すべてに効きます)"
            ));
            return None;
        }
        let bound = match md.scope {
            ScopeKind::State => self.scope.state,
            ScopeKind::Province => self.scope.province,
            _ => true,
        };
        if !bound {
            self.errors.push(format!(
                "{at}: 修正値 `{id}` は {0} スコープですが、ここでは {0} が束縛されていません (every・best・with の中で書いてください)",
                md.scope.name()
            ));
            return None;
        }
        Some(m)
    }
}

/// AI 方針の名前 (`scenario.json` の `ai_profiles` と、常にある `default`)。
fn profile_names(world: &World) -> BTreeSet<String> {
    let mut profiles: BTreeSet<String> = world.scenario.ai_profiles.keys().cloned().collect();
    profiles.insert("default".to_string());
    profiles
}

pub(crate) fn check_id(errors: &mut Vec<String>, seen: &mut BTreeSet<String>, kind: &str, id: &str) {
    if !is_valid_id(id) {
        errors.push(format!(
            "{kind} の id `{id}` は英小文字で始まり英小文字・数字・_ だけの 32 文字以内にしてください"
        ));
    }
    if !seen.insert(id.to_string()) {
        errors.push(format!("{kind} の id `{id}` が重複しています"));
    }
}

pub(crate) fn resolve_cost(
    world: &World,
    at: &str,
    cost: &Option<CostDef>,
    errors: &mut Vec<String>,
) -> Vec<Fixed> {
    let n = world.catalog.resources.len().max(1);
    let mut out = vec![Fixed::ZERO; n];
    match cost {
        None => {}
        Some(CostDef::Main(v)) => out[0] = *v,
        Some(CostDef::PerResource(map)) => {
            for (id, v) in map {
                match world.catalog.resource_by_id(id) {
                    Some(r) => out[usize::from(r.0)] = *v,
                    None => errors.push(format!(
                        "{at}.cost: 資源 `{id}` は resources.json にありません"
                    )),
                }
            }
        }
    }
    for v in &out {
        if *v < Fixed::ZERO {
            errors.push(format!("{at}.cost: 費用は 0 以上にしてください ({v})"));
        }
    }
    if out.iter().any(|&v| v > Fixed::ZERO) && !world.resources_enabled() {
        errors.push(format!(
            "{at}.cost: このシナリオは資源の仕組みが無効なので費用を書けません"
        ));
    }
    out
}

/// `events.json` を検証して [`Scripted`] にする (変数・AI 方針・カタログを読んだ後に呼ぶ)。
pub(crate) fn compile(world: &World, file: &EventsFile) -> Result<Scripted, Vec<String>> {
    let mut errors = Vec::new();
    if file.decisions.len() > MAX_ENTRIES
        || file.events.len() > MAX_ENTRIES
        || file.scripted_effects.len() > MAX_ENTRIES
    {
        return Err(vec![format!(
            "決定・イベント・scripted_effects はそれぞれ {MAX_ENTRIES} 個までです"
        )]);
    }
    let mut seen = BTreeSet::new();
    for d in &file.decisions {
        check_id(&mut errors, &mut seen, "decision", &d.id);
    }
    let mut seen = BTreeSet::new();
    for e in &file.events {
        check_id(&mut errors, &mut seen, "event", &e.id);
        if e.options.is_empty() || e.options.len() > MAX_OPTIONS {
            errors.push(format!(
                "event `{}`: options は 1 個以上 {MAX_OPTIONS} 個以下です",
                e.id
            ));
        }
        if e.chance_permille > 1000 {
            errors.push(format!(
                "event `{}`: chance_permille は 1000 以下です",
                e.id
            ));
        }
    }
    for name in file.scripted_effects.keys() {
        if !is_valid_id(name) {
            errors.push(format!(
                "scripted_effects の名前 `{name}` は id の形にしてください"
            ));
        }
    }
    let mut ctx = Ctx {
        world,
        scope: CompileScope::default(),
        profiles: profile_names(world),
        effect_names: file
            .scripted_effects
            .keys()
            .enumerate()
            .map(|(i, k)| (k.clone(), i as u16))
            .collect(),
        event_ids: file
            .events
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i as u16))
            .collect(),
        errors,
    };

    let effects: Vec<(String, Vec<Effect>)> = file
        .scripted_effects
        .iter()
        .map(|(name, defs)| {
            (
                name.clone(),
                ctx.effects(&format!("scripted_effects.{name}"), defs, 0),
            )
        })
        .collect();
    // `call` の循環を調べる (深さ優先。0 = 未訪問、1 = 途中、2 = 済み)。
    {
        fn calls(effects: &[Effect], out: &mut Vec<u16>) {
            for e in effects {
                match e {
                    Effect::Call { effect } => out.push(*effect),
                    Effect::If {
                        then, otherwise, ..
                    } => {
                        calls(then, out);
                        calls(otherwise, out);
                    }
                    Effect::With { effects, .. }
                    | Effect::Every { effects, .. }
                    | Effect::Best { effects, .. } => calls(effects, out),
                    _ => {}
                }
            }
        }
        let graph: Vec<Vec<u16>> = effects
            .iter()
            .map(|(_, e)| {
                let mut v = Vec::new();
                calls(e, &mut v);
                v
            })
            .collect();
        let mut mark = vec![0u8; graph.len()];
        fn visit(i: usize, graph: &[Vec<u16>], mark: &mut [u8]) -> bool {
            match mark[i] {
                1 => return true,
                2 => return false,
                _ => {}
            }
            mark[i] = 1;
            for &j in &graph[i] {
                if visit(usize::from(j), graph, mark) {
                    return true;
                }
            }
            mark[i] = 2;
            false
        }
        for (i, (name, _)) in effects.iter().enumerate() {
            if visit(i, &graph, &mut mark) {
                ctx.errors.push(format!(
                    "scripted_effects `{name}` の call が循環しています"
                ));
                break;
            }
        }
    }

    let mut decisions = Vec::new();
    for d in &file.decisions {
        let at = format!("decision `{}`", d.id);
        let cost = resolve_cost(world, &at, &d.cost, &mut ctx.errors);
        let visible = d
            .visible
            .as_ref()
            .and_then(|s| ctx.expr(&format!("{at}.visible"), s, ValueType::Bool));
        let available = d
            .available
            .as_ref()
            .and_then(|s| ctx.expr(&format!("{at}.available"), s, ValueType::Bool));
        let effects = ctx.effects(&format!("{at}.effects"), &d.effects, 0);
        let weight = ctx.weight(&at, &d.ai_weight, &d.ai_weight_by_profile);
        decisions.push(Decision {
            id: d.id.clone(),
            name: d.name.clone(),
            desc: d.desc.clone(),
            cost,
            cooldown_days: d.cooldown_days,
            once: d.once,
            visible,
            available,
            effects,
            weight,
        });
    }
    let mut events = Vec::new();
    for e in &file.events {
        let at = format!("event `{}`", e.id);
        let trigger = e
            .trigger
            .as_ref()
            .and_then(|s| ctx.expr(&format!("{at}.trigger"), s, ValueType::Bool));
        let options = e
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let at = format!("{at}.options[{i}]");
                EventOption {
                    name: o.name.clone(),
                    effects: ctx.effects(&format!("{at}.effects"), &o.effects, 0),
                    weight: ctx.weight(&at, &o.ai_weight, &o.ai_weight_by_profile),
                }
            })
            .collect();
        events.push(ScriptedEvent {
            id: e.id.clone(),
            title: e.title.clone(),
            desc: e.desc.clone(),
            chance_permille: e.chance_permille,
            once: e.once,
            cooldown_days: e.cooldown_days,
            timeout_days: e.timeout_days,
            options,
            trigger,
        });
    }
    let mut ai_conditions = BTreeMap::new();
    for (name, c) in &file.ai_conditions {
        if !ctx.profiles.contains(name) {
            ctx.errors.push(format!(
                "ai_conditions: AI 方針 `{name}` は scenario.json の ai_profiles にありません (既定は default)"
            ));
            continue;
        }
        let at = format!("ai_conditions.{name}");
        let declare_war = c
            .declare_war
            .as_ref()
            .and_then(|s| ctx.expr(&format!("{at}.declare_war"), s, ValueType::Bool));
        let recruit = c
            .recruit
            .as_ref()
            .and_then(|s| ctx.expr(&format!("{at}.recruit"), s, ValueType::Bool));
        ai_conditions.insert(
            name.clone(),
            AiConditions {
                declare_war,
                recruit,
            },
        );
    }
    let mut on_actions: [Vec<Effect>; 7] = Default::default();
    for action in OnAction::ALL {
        ctx.scope = CompileScope {
            province: action.binds_province(),
            state: false,
            other: action.binds_other(),
        };
        on_actions[action as usize] = ctx.effects(
            &format!("on_actions.{}", action.name()),
            file.on_actions.get(action),
            0,
        );
        ctx.scope = CompileScope::default();
    }
    if !ctx.errors.is_empty() {
        return Err(ctx.errors);
    }
    let canonical = serde_json::to_vec(file).unwrap_or_default();
    Ok(Scripted {
        present: true,
        canonical,
        effects,
        decisions,
        events,
        ai_conditions,
        on_actions,
    })
}

// ---- 実行 ----

/// AI の条件の種類。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum AiCondition {
    DeclareWar,
    Recruit,
}

impl World {
    /// イベント・ディシジョンの静的データ。
    pub fn scripted(&self) -> &Scripted {
        &self.scripted
    }

    /// 保留中のイベント (ID 昇順)。
    pub fn pending_events(&self) -> &[PendingEvent] {
        &self.pending_events
    }

    /// 決定を最後に実行した日 (`None` = 未実行)。
    pub fn decision_last_used(&self, realm: RealmId, decision: usize) -> Option<u64> {
        self.decision_uses.get(&(realm, decision as u16)).copied()
    }

    /// イベントが最後に起きた日 (`None` = 未発生)。
    pub fn event_last_fired(&self, realm: RealmId, event: usize) -> Option<u64> {
        self.event_fires.get(&(realm, event as u16)).copied()
    }

    fn eval_bool(&self, realm: RealmId, expr: &Expr) -> Result<bool, String> {
        self.eval_bool_in(Bindings::realm(realm), expr)
    }

    fn eval_bool_in(&self, scope: Bindings, expr: &Expr) -> Result<bool, String> {
        self.bool_result(crate::script::evaluate(self, expr, scope))
    }

    /// イベントの `trigger` を、Realm ごとの集計 `counts` を使い回して評価する。
    fn eval_trigger(
        &self,
        realm: RealmId,
        trigger: &Expr,
        counts: &OnceCell<RealmCounts>,
    ) -> Result<bool, String> {
        let scope = Bindings::realm(realm);
        self.bool_result(crate::script::evaluate_with_counts(self, trigger, scope, counts))
    }

    pub(crate) fn bool_result(&self, value: Result<Value, EvalError>) -> Result<bool, String> {
        match value {
            Ok(Value::Bool(b)) => Ok(b),
            Ok(v) => Err(format!("bool 以外の値 {}", self.format_value(v))),
            Err(e) => Err(e.to_string()),
        }
    }

    fn eval_fixed(&self, realm: RealmId, expr: &Expr) -> Result<Fixed, String> {
        self.eval_fixed_in(Bindings::realm(realm), expr)
    }

    fn eval_fixed_in(&self, scope: Bindings, expr: &Expr) -> Result<Fixed, String> {
        self.fixed_result(crate::script::evaluate(self, expr, scope))
    }

    pub(crate) fn fixed_result(&self, value: Result<Value, EvalError>) -> Result<Fixed, String> {
        match value {
            Ok(Value::Fixed(v)) => Ok(v),
            Ok(v) => Err(format!("fixed 以外の値 {}", self.format_value(v))),
            Err(e) => Err(e.to_string()),
        }
    }

    /// AI の条件 (`ai_conditions`)。書かれていなければ `None` (条件なし)。
    pub(crate) fn ai_condition(&self, realm: RealmId, kind: AiCondition) -> Option<bool> {
        let data = &self.scripted;
        if data.ai_conditions.is_empty() {
            return None;
        }
        fn pick(c: &AiConditions, kind: AiCondition) -> Option<&Expr> {
            match kind {
                AiCondition::DeclareWar => c.declare_war.as_ref(),
                AiCondition::Recruit => c.recruit.as_ref(),
            }
        }
        let expr = self
            .ai_profile_name(realm)
            .and_then(|n| data.ai_conditions.get(n))
            .and_then(|c| pick(c, kind))
            .or_else(|| {
                data.ai_conditions
                    .get("default")
                    .and_then(|c| pick(c, kind))
            })?;
        // 評価の失敗は「許さない」とみなす (決定論的。AI は何もしない側に倒す)。
        Some(self.eval_bool(realm, expr).unwrap_or(false))
    }

    /// `realm` の AI 方針で使う重みの式 (書かれていなければ `None` で、重みは 1)。
    pub(crate) fn weight_expr<'w>(&self, realm: RealmId, w: &'w Weight) -> Option<&'w Expr> {
        self.ai_profile_name(realm)
            .and_then(|n| w.by_profile.get(n))
            .or(w.base.as_ref())
    }

    fn weight_of(&self, realm: RealmId, w: &Weight) -> Result<Fixed, String> {
        match self.weight_expr(realm, w) {
            Some(e) => self.eval_fixed(realm, e),
            None => Ok(Fixed::ONE),
        }
    }

    /// 決定を `realm` が実行できるか (できなければ理由)。`visible` が偽なら `Err` の先頭は「表示されない」。
    pub fn decision_check(&self, realm: RealmId, decision: usize) -> Result<(), String> {
        let Some(d) = self.scripted.decisions.get(decision) else {
            return Err("決定がありません".into());
        };
        if realm.0 == 0 || self.realm(realm).is_none() {
            return Err("陣営がありません".into());
        }
        if self.realm(realm).is_some_and(|r| r.parent.is_some()) {
            return Err("宗主のいる陣営は決定を実行できません".into());
        }
        if self.match_outcome.is_some() {
            return Err("決着がついています".into());
        }
        if self.eliminated_realms.contains(&realm) {
            return Err("脱落しています".into());
        }
        if let Some(v) = &d.visible {
            if !self.eval_bool(realm, v)? {
                return Err("条件を満たしていません (表示されない)".into());
            }
        }
        let today = self.clock.day_index();
        if let Some(&last) = self.decision_uses.get(&(realm, decision as u16)) {
            if d.once {
                return Err("実行済みです (1 回だけ)".into());
            }
            let ready = last + u64::from(d.cooldown_days);
            if today < ready {
                return Err(format!("あと {} 日は実行できません", ready - today));
            }
        }
        if let Some(a) = &d.available {
            if !self.eval_bool(realm, a)? {
                return Err("条件を満たしていません".into());
            }
        }
        self.check_costs(realm, &d.cost)
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 決定が表示されるか (`visible` が真で、once で使い切っていない)。
    pub fn decision_visible(&self, realm: RealmId, decision: usize) -> bool {
        let Some(d) = self.scripted.decisions.get(decision) else {
            return false;
        };
        if d.once && self.decision_uses.contains_key(&(realm, decision as u16)) {
            return false;
        }
        d.visible
            .as_ref()
            .is_none_or(|v| self.eval_bool(realm, v).unwrap_or(false))
    }

    /// `ExecuteDecision` の本体。
    pub(crate) fn cmd_execute_decision(
        &mut self,
        realm: RealmId,
        decision: &str,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_realm(realm)?;
        let idx = self
            .scripted
            .decision_index(decision)
            .ok_or_else(|| CommandError::UnknownDecision(decision.to_string()))?;
        self.decision_check(realm, idx)
            .map_err(|reason| CommandError::DecisionUnavailable {
                decision: decision.to_string(),
                reason,
            })?;
        let data = Arc::clone(&self.scripted);
        let d = &data.decisions[idx];
        for (i, &c) in d.cost.iter().enumerate() {
            if c > Fixed::ZERO {
                self.add_stockpile_of(realm, ResourceId(i as u16), -c);
            }
        }
        self.decision_uses
            .insert((realm, idx as u16), self.clock.day_index());
        let mut events = vec![WorldEvent::DecisionTaken {
            realm,
            decision: d.id.clone(),
        }];
        let source = format!("decision {}", d.id);
        self.run_effects(realm, &d.effects, &source, 0, &mut events);
        Ok((
            format!("{} が「{}」を実行しました", self.realm_label(realm), d.name),
            events,
        ))
    }

    /// `ChooseEventOption` の本体。
    pub(crate) fn cmd_choose_event_option(
        &mut self,
        realm: RealmId,
        pending: u32,
        option: u8,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_realm(realm)?;
        let pos = self
            .pending_events
            .iter()
            .position(|p| p.id == pending)
            .ok_or(CommandError::UnknownPendingEvent(pending))?;
        let p = self.pending_events[pos];
        if p.realm != realm {
            return Err(CommandError::PendingEventNotOwned { pending, realm });
        }
        let data = Arc::clone(&self.scripted);
        let ev = &data.events[usize::from(p.event)];
        if usize::from(option) >= ev.options.len() {
            return Err(CommandError::UnknownEventOption { pending, option });
        }
        let mut events = Vec::new();
        self.resolve_pending(pos, option, false, &mut events);
        Ok((
            format!(
                "{} が「{}」で「{}」を選びました",
                self.realm_label(realm),
                ev.title,
                ev.options[usize::from(option)].name
            ),
            events,
        ))
    }

    fn resolve_pending(
        &mut self,
        pos: usize,
        option: u8,
        timeout: bool,
        events: &mut Vec<WorldEvent>,
    ) {
        let p = self.pending_events.remove(pos);
        let data = Arc::clone(&self.scripted);
        let ev = &data.events[usize::from(p.event)];
        events.push(WorldEvent::EventOptionChosen {
            realm: p.realm,
            pending: p.id,
            event: ev.id.clone(),
            option,
            timeout,
        });
        let source = format!("event {} option {option}", ev.id);
        self.run_effects(
            p.realm,
            &ev.options[usize::from(option)].effects,
            &source,
            0,
            events,
        );
    }

    /// 修正値の付け外しの相手 (陣営の修正値なら `None` で、束縛中の `realm` に付ける。M7c-2)。
    fn modifier_place(&self, m: u16, scope: Bindings) -> Result<Option<ModifierPlace>, String> {
        let unbound = |what: &str| format!("{what} が束縛されていません");
        Ok(match self.modifiers.get(m).map(|md| md.scope) {
            Some(ScopeKind::State) => {
                Some(ModifierPlace::State(scope.state.ok_or_else(|| unbound("state"))?))
            }
            Some(ScopeKind::Province) => Some(ModifierPlace::Province(
                scope.province.ok_or_else(|| unbound("province"))?,
            )),
            _ => None,
        })
    }

    /// 効果・trigger の失敗: `ScriptEffectFailed` を出し、診断にも残す (M5a)。
    pub(crate) fn effect_failed(
        &mut self,
        realm: RealmId,
        source: String,
        reason: String,
        events: &mut Vec<WorldEvent>,
    ) {
        self.record_diagnostic(
            crate::diagnostics::DiagnosticKind::EffectFailed,
            realm,
            None,
            &source,
            Some(&reason),
        );
        events.push(WorldEvent::ScriptEffectFailed {
            realm,
            source,
            reason,
        });
    }

    fn fire_event(&mut self, realm: RealmId, event: u16, events: &mut Vec<WorldEvent>) {
        if self.pending_events.len() >= MAX_PENDING {
            let source = format!("event {}", self.scripted.events[usize::from(event)].id);
            let reason = format!("保留中のイベントが上限 ({MAX_PENDING}) に達したので捨てました");
            self.effect_failed(realm, source, reason, events);
            return;
        }
        let id = self.next_pending_event;
        self.next_pending_event = self.next_pending_event.wrapping_add(1);
        let day = self.clock.day_index();
        self.pending_events.push(PendingEvent {
            id,
            realm,
            event,
            day,
        });
        self.event_fires.insert((realm, event), day);
        events.push(WorldEvent::EventFired {
            realm,
            pending: id,
            event: self.scripted.events[usize::from(event)].id.clone(),
        });
    }

    /// 決定・イベントの選択肢の効果の列を `realm` (と `root`) で実行する (1 回の実行)。
    fn run_effects(
        &mut self,
        realm: RealmId,
        effects: &[Effect],
        source: &str,
        depth: u32,
        events: &mut Vec<WorldEvent>,
    ) {
        let mut budget = EffectBudget::new();
        self.run_effects_in(Bindings::realm(realm), effects, source, depth, &mut budget, events);
    }

    /// 効果の列を `scope` (`realm` と `root` は必ず束縛。`on_province_controller_changed` は `province` も、
    /// M7c-1 の `with`・`every`・`best` の中は束縛し直した実体も) で実行する。
    pub(crate) fn run_effects_in(
        &mut self,
        scope: Bindings,
        effects: &[Effect],
        source: &str,
        depth: u32,
        budget: &mut EffectBudget,
        events: &mut Vec<WorldEvent>,
    ) {
        let realm = scope.root.or(scope.realm).unwrap_or(RealmId(0));
        for e in effects {
            if budget.exhausted {
                return;
            }
            let result = budget
                .spend(1)
                .and_then(|()| self.run_effect(scope, e, source, depth, budget, events));
            if let Err(reason) = result {
                self.effect_failed(realm, source.to_string(), reason, events);
            }
        }
    }

    fn run_effect(
        &mut self,
        scope: Bindings,
        effect: &Effect,
        source: &str,
        depth: u32,
        budget: &mut EffectBudget,
        events: &mut Vec<WorldEvent>,
    ) -> Result<(), String> {
        let realm = scope.realm.unwrap_or(RealmId(0));
        match effect {
            Effect::AddResource { resource, amount } => {
                let amount = self.eval_fixed_in(scope, amount)?;
                let have = self.stockpile_of(realm, *resource);
                let mut next = (have + amount).max(Fixed::ZERO);
                if let Some(max) = self.catalog.resource(*resource).and_then(|r| r.max) {
                    next = next.min(max.max(have));
                }
                self.add_stockpile_of(realm, *resource, next - have);
                Ok(())
            }
            Effect::SetVariable { var, scope: kind, value } => {
                let v = crate::script::evaluate(self, value, scope).map_err(|e| e.to_string())?;
                let decl = &self.script.variables()[*var as usize];
                crate::script::check_range(decl, v)?;
                let unbound = || format!("{} が束縛されていません", kind.name());
                let key = match kind {
                    ScopeKind::Global => ScopeKey::Global,
                    ScopeKind::Realm => ScopeKey::Realm(realm),
                    ScopeKind::Province => ScopeKey::Province(scope.province.ok_or_else(unbound)?),
                    ScopeKind::State => ScopeKey::State(scope.state.ok_or_else(unbound)?),
                    ScopeKind::Unit => return Err(unbound()),
                };
                if v == decl.default {
                    self.variables.remove(&(*var, key));
                } else {
                    self.variables.insert((*var, key), v);
                }
                Ok(())
            }
            Effect::ReinforceUnits { amount } => {
                let amount = self.eval_fixed_in(scope, amount)?;
                if amount <= Fixed::ZERO {
                    return Ok(());
                }
                let mut fighting: Vec<_> = self
                    .battles
                    .iter()
                    .flat_map(|b| b.attackers.iter().chain(b.defenders.iter()).copied())
                    .collect();
                fighting.sort_unstable();
                for i in 0..self.units.len() {
                    let u = &self.units[i];
                    if self.top_realm(u.owner) != realm || fighting.binary_search(&u.id).is_ok() {
                        continue;
                    }
                    let max = self.catalog.unit_type(u.unit_type).max_strength;
                    if u.strength < max {
                        let add = amount.min(max - u.strength);
                        self.units[i].strength += add;
                    }
                }
                Ok(())
            }
            Effect::SpawnUnits { unit_type, count } => {
                let busy: BTreeSet<_> = self.battles.iter().map(|b| b.province).collect();
                let candidates = |owned: bool| {
                    self.provinces.iter().find(|p| {
                        p.id.0 != 0
                            && p.kind == ProvinceKind::Land
                            && p.controller == Some(realm)
                            && (!owned || self.province_owner(p.id) == realm)
                            && !busy.contains(&p.id)
                    })
                };
                let site = candidates(true)
                    .or_else(|| candidates(false))
                    .map(|p| p.id)
                    .ok_or_else(|| {
                        "部隊を置ける (支配していて戦闘のない) 陸地がありません".to_string()
                    })?;
                let ty = self.catalog.unit_type(*unit_type).id.clone();
                let ty = self.catalog.unit_types_declared.then_some(ty);
                for _ in 0..*count {
                    let (_, ev) = self
                        .cmd_spawn_unit(realm, site, ty.as_deref())
                        .map_err(|e| e.to_string())?;
                    events.extend(ev);
                }
                Ok(())
            }
            Effect::DeclareWar { target } => {
                let t = self.eval_realm(scope, target)?;
                let (_, ev) = self.cmd_declare_war(realm, t).map_err(|e| e.to_string())?;
                events.extend(ev);
                Ok(())
            }
            Effect::MakePeace { target, terms } => {
                let t = self.eval_realm(scope, target)?;
                let (_, ev) = self.cmd_make_peace(realm, t, *terms).map_err(|e| e.to_string())?;
                events.extend(ev);
                Ok(())
            }
            Effect::FireEvent { event } => {
                self.fire_event(realm, *event, events);
                Ok(())
            }
            Effect::If {
                limit,
                then,
                otherwise,
            } => {
                let branch = if self.eval_bool_in(scope, limit)? {
                    then
                } else {
                    otherwise
                };
                if depth >= MAX_EFFECT_DEPTH {
                    return Err("効果の入れ子が深すぎます".into());
                }
                self.run_effects_in(scope, branch, source, depth + 1, budget, events);
                Ok(())
            }
            Effect::Call { effect } => {
                if depth >= MAX_EFFECT_DEPTH {
                    return Err("効果の入れ子が深すぎます".into());
                }
                let data = Arc::clone(&self.scripted);
                let (name, body) = &data.effects[usize::from(*effect)];
                let source = format!("{source} > {name}");
                // 中身は `realm` と `root` だけで型付けしてある。呼び出し側の県・ステートを渡すと、`this` が
                // 型付けのとき (陣営) と違うものを指してしまう。
                let inner = Bindings {
                    realm: scope.realm,
                    root: scope.root,
                    ..Bindings::default()
                };
                self.run_effects_in(inner, body, &source, depth + 1, budget, events);
                Ok(())
            }
            Effect::AddModifier { modifier, days } => {
                match self.modifier_place(*modifier, scope)? {
                    Some(place) => {
                        self.add_place_modifier(place, *modifier, *days, source, events)
                    }
                    None => self.add_modifier(realm, *modifier, *days, source, events),
                }
            }
            Effect::RemoveModifier { modifier } => {
                match self.modifier_place(*modifier, scope)? {
                    Some(place) => self.remove_place_modifier(place, *modifier, false, events),
                    None => self.remove_modifier(realm, *modifier, events),
                }
                Ok(())
            }
            Effect::ChangeBuilding { building, by } => {
                let by = self.eval_amount(by, scope, &OnceCell::new())?;
                let unbound = |what: &str| format!("{what} が束縛されていません");
                let place = match self.buildings.buildings()[usize::from(*building)].scope {
                    ScopeKind::State => ModifierPlace::State(scope.state.ok_or_else(|| unbound("state"))?),
                    _ => ModifierPlace::Province(scope.province.ok_or_else(|| unbound("province"))?),
                };
                self.change_building(place, *building, by, events)
            }
            Effect::With {
                realm: r,
                province,
                state,
                effects,
            } => {
                if depth >= MAX_EFFECT_DEPTH {
                    return Err("効果の入れ子が深すぎます".into());
                }
                let mut inner = scope;
                if let Some(e) = r {
                    let r = self.eval_realm(scope, e)?;
                    if self.realm(r).is_none() {
                        return Err(format!("陣営 {} はありません", r.0));
                    }
                    inner.realm = Some(r);
                }
                if let Some(e) = province {
                    match crate::script::evaluate(self, e, scope) {
                        Ok(Value::Province(p)) if p.0 != 0 && self.province(p).is_some() => {
                            inner.province = Some(p);
                        }
                        Ok(v) => return Err(format!("県 {} はありません", self.format_value(v))),
                        Err(e) => return Err(e.to_string()),
                    }
                }
                if let Some(e) = state {
                    match crate::script::evaluate(self, e, scope) {
                        Ok(Value::State(s)) if s.0 != 0 && self.state(s).is_some() => {
                            inner.state = Some(s);
                        }
                        Ok(v) => return Err(format!("ステート {} はありません", self.format_value(v))),
                        Err(e) => return Err(e.to_string()),
                    }
                }
                self.run_effects_in(inner, effects, source, depth + 1, budget, events);
                Ok(())
            }
            Effect::Every {
                over,
                limit,
                effects,
            } => {
                if depth >= MAX_EFFECT_DEPTH {
                    return Err("効果の入れ子が深すぎます".into());
                }
                let targets = self.select_targets(scope, *over, limit.as_ref(), None, budget)?;
                for t in targets {
                    if budget.exhausted {
                        break;
                    }
                    self.run_effects_in(t, effects, source, depth + 1, budget, events);
                }
                Ok(())
            }
            Effect::Best {
                over,
                limit,
                score,
                effects,
            } => {
                if depth >= MAX_EFFECT_DEPTH {
                    return Err("効果の入れ子が深すぎます".into());
                }
                let targets = self.select_targets(scope, *over, limit.as_ref(), Some(score), budget)?;
                if let Some(&t) = targets.first() {
                    self.run_effects_in(t, effects, source, depth + 1, budget, events);
                }
                Ok(())
            }
            Effect::Command(c) => {
                let cmd = self.build_command(scope, c)?;
                let res = self
                    .apply_command_without_on_actions(cmd)
                    .map_err(|e| e.to_string())?;
                events.extend(res.events);
                Ok(())
            }
        }
    }

    /// M7c-1: `every`・`best` の対象を先に決める。`score` が無ければ `limit` を満たす要素すべて (ID 昇順)、
    /// あれば `score` が最大の 1 つ (同点は ID が最小) を、要素を束縛した `Bindings` で返す。
    /// 要素 1 つの評価を 1 として `budget` に数える。評価に失敗したら全体を失敗にする。
    fn select_targets(
        &self,
        scope: Bindings,
        over: Over,
        limit: Option<&Expr>,
        score: Option<&Expr>,
        budget: &mut EffectBudget,
    ) -> Result<Vec<Bindings>, String> {
        let elems: Vec<Bindings> = match over {
            Over::Realms => self
                .realms
                .iter()
                .skip(1)
                .map(|r| Bindings {
                    realm: Some(r.id),
                    ..scope
                })
                .collect(),
            Over::Provinces => self
                .provinces
                .iter()
                .skip(1)
                .map(|p| Bindings {
                    province: Some(p.id),
                    ..scope
                })
                .collect(),
            Over::States => self
                .states
                .iter()
                .skip(1)
                .map(|s| Bindings {
                    state: Some(s.id),
                    ..scope
                })
                .collect(),
        };
        budget.spend(elems.len())?;
        let mut out = Vec::new();
        let mut best: Option<Fixed> = None;
        for b in elems {
            if let Some(l) = limit {
                if !self.eval_bool_in(b, l)? {
                    continue;
                }
            }
            match score {
                None => out.push(b),
                Some(e) => {
                    let v = self.eval_fixed_in(b, e)?;
                    // 要素は ID 昇順に並んでいるので、厳密に大きいときだけ入れ替えれば同点は ID が最小。
                    if best.is_none_or(|x| v > x) {
                        best = Some(v);
                        out.clear();
                        out.push(b);
                    }
                }
            }
        }
        Ok(out)
    }

    /// M7c-1: 効果から `SimCommand` を作る (省略した欄は束縛から取る)。
    fn build_command(&self, scope: Bindings, c: &CommandEffect) -> Result<crate::SimCommand, String> {
        use crate::SimCommand as C;
        let realm = scope.realm.ok_or("realm が束縛されていません")?;
        let realm_or = |e: &Option<Expr>| -> Result<RealmId, String> {
            match e {
                None => Ok(realm),
                Some(e) => self.eval_realm(scope, e),
            }
        };
        Ok(match c {
            CommandEffect::SetStateOwner { state, owner } => {
                let state = match state {
                    None => scope.state.ok_or("state が束縛されていません")?,
                    Some(e) => match crate::script::evaluate(self, e, scope) {
                        Ok(Value::State(s)) => s,
                        Ok(v) => return Err(format!("state 以外の値 {}", self.format_value(v))),
                        Err(e) => return Err(e.to_string()),
                    },
                };
                C::SetOwner {
                    state,
                    realm: realm_or(owner)?,
                }
            }
            CommandEffect::SetProvinceController {
                province,
                controller,
            } => {
                let province = match province {
                    None => scope.province.ok_or("province が束縛されていません")?,
                    Some(e) => match crate::script::evaluate(self, e, scope) {
                        Ok(Value::Province(p)) => p,
                        Ok(v) => return Err(format!("province 以外の値 {}", self.format_value(v))),
                        Err(e) => return Err(e.to_string()),
                    },
                };
                C::SetController {
                    province,
                    realm: realm_or(controller)?,
                }
            }
            CommandEffect::Annex { target } => C::Annex {
                target: self.eval_realm(scope, target)?,
                by: realm,
            },
            CommandEffect::SetParent { parent } => {
                let parent = match crate::script::evaluate(self, parent, scope) {
                    Ok(Value::Realm(r)) => (r.0 != 0).then_some(r),
                    Ok(v) => return Err(format!("realm 以外の値 {}", self.format_value(v))),
                    Err(e) => return Err(e.to_string()),
                };
                C::SetParent { realm, parent }
            }
            CommandEffect::ProposePeace { target, terms } => C::ProposePeace {
                from: realm,
                to: self.eval_realm(scope, target)?,
                terms: *terms,
            },
            CommandEffect::Pair { kind, target } => {
                let t = self.eval_realm(scope, target)?;
                match kind {
                    PairCommand::FormAlliance => C::FormAlliance { a: realm, b: t },
                    PairCommand::ProposeAlliance => C::ProposeAlliance { from: realm, to: t },
                    PairCommand::BreakAlliance => C::BreakAlliance { a: realm, b: t },
                    PairCommand::JoinCoalition => C::JoinCoalition { realm, target: t },
                    PairCommand::LeaveCoalition => C::LeaveCoalition { realm, target: t },
                }
            }
        })
    }

    // ---- M5a: on_actions ----

    /// `on_actions` の効果の列を `realm` (と州) について実行する (決着後は何もしない)。
    fn run_on_action(
        &mut self,
        action: OnAction,
        realm: RealmId,
        province: Option<crate::types::ProvinceId>,
        other: Option<RealmId>,
        events: &mut Vec<WorldEvent>,
    ) {
        if realm.0 == 0 || self.match_outcome.is_some() {
            return;
        }
        // 脱落した陣営には `on_realm_eliminated` 以外を走らせない (最後の州を失った同じ日の
        // 支配変更フックが、もう復活しない陣営に修正値を残さないように)。
        if action != OnAction::RealmEliminated && self.eliminated_realms.contains(&realm) {
            return;
        }
        let data = Arc::clone(&self.scripted);
        let effects = &data.on_actions[action as usize];
        if effects.is_empty() {
            return;
        }
        self.record_diagnostic(
            crate::diagnostics::DiagnosticKind::OnAction,
            realm,
            province,
            action.name(),
            None,
        );
        let scope = Bindings {
            realm: Some(realm),
            root: Some(realm),
            province,
            other,
            ..Bindings::default()
        };
        let mut budget = EffectBudget::new();
        self.run_effects_in(scope, effects, action.name(), 0, &mut budget, events);
    }

    /// `on_startup` / `on_monthly` の対象: 脱落していない最上位陣営 (ID 昇順)。
    fn on_action_realms(&self) -> Vec<RealmId> {
        self.realms
            .iter()
            .filter(|r| r.id.0 != 0 && r.parent.is_none() && !self.eliminated_realms.contains(&r.id))
            .map(|r| r.id)
            .collect()
    }

    /// ロードの最後: `on_startup` を陣営ごとに実行する (出たイベントにも `on_actions` を走らせる。
    /// イベント列は捨てるが、失敗は診断に残る)。
    pub(crate) fn run_startup_on_actions(&mut self) {
        if !self.scripted.has_on_action(OnAction::Startup) {
            return;
        }
        let mut events = Vec::new();
        for realm in self.on_action_realms() {
            self.run_on_action(OnAction::Startup, realm, None, None, &mut events);
        }
        self.dispatch_on_actions(&mut events, 0);
    }

    /// 日次処理: 月初 (暦の日が 1) なら `on_monthly` を陣営ごとに実行する。
    pub(crate) fn run_monthly_on_actions(&mut self, events: &mut Vec<WorldEvent>) {
        if !self.scripted.has_on_action(OnAction::Monthly) {
            return;
        }
        let (_, _, day) = self.clock.ymd_at_day(self.clock.day_index());
        if day != 1 {
            return;
        }
        for realm in self.on_action_realms() {
            self.run_on_action(OnAction::Monthly, realm, None, None, events);
        }
    }

    /// `events[start..]` の戦争・支配・脱落の出来事に `on_actions` を走らせる。効果が出したイベントにも
    /// 世代ごとに走らせ、[`MAX_ON_ACTION_DEPTH`] 世代を超えたら打ち切って診断に残す。
    ///
    /// - `WarDeclared { a, b }`: `on_war_declared` を `a` → `b` (最上位陣営、ID 昇順) で 1 回ずつ。
    /// - `ProvinceControllerChanged`: `on_province_controller_changed` を旧支配者 → 新支配者 (無所属は除く)
    ///   で 1 回ずつ。どちらも州を `province` (と `this`) に束縛する。どちらの立場かは
    ///   `province.controller == realm` (新支配者) で見分ける。
    /// - `RealmEliminated { realm }`: `on_realm_eliminated` をその陣営で。
    /// - (M5b) `ProvinceOwnerChanged`: `on_province_owner_changed` を旧所有者 → 新所有者で 1 回ずつ (州を束縛)。
    ///
    /// M5a Step 4: 走らせる前と各世代の後に、支配・所有の変化から臨時首都を計算し直す
    /// ([`World::refresh_temporary_capitals`]。`TemporaryCapitalChanged` はその世代の末尾に足される)。
    pub(crate) fn dispatch_on_actions(&mut self, events: &mut Vec<WorldEvent>, start: usize) {
        // M5b Step 2: 戦争中の組の支配の変化 (戦線が動いた日) を記録する。
        self.note_front_moves(&events[start..]);
        self.refresh_temporary_capitals(events, start);
        if !self.scripted.has_event_on_actions() {
            return;
        }
        let mut start = start;
        for depth in 0..=MAX_ON_ACTION_DEPTH {
            let end = events.len();
            if start >= end {
                return;
            }
            if depth == MAX_ON_ACTION_DEPTH {
                let realm = (start..end)
                    .find_map(|i| match &events[i] {
                        WorldEvent::ModifierAdded { realm, .. } => Some(*realm),
                        _ => None,
                    })
                    .unwrap_or(RealmId(0));
                self.effect_failed(
                    realm,
                    "on_actions".to_string(),
                    format!("on_actions の連鎖が {MAX_ON_ACTION_DEPTH} 段を超えたので打ち切りました"),
                    events,
                );
                return;
            }
            for i in start..end {
                match events[i] {
                    WorldEvent::WarDeclared { a, b } => {
                        self.run_on_action(OnAction::WarDeclared, a, None, Some(b), events);
                        self.run_on_action(OnAction::WarDeclared, b, None, Some(a), events);
                    }
                    WorldEvent::PeaceConcluded { a, b, .. } => {
                        self.run_on_action(OnAction::Peace, a, None, Some(b), events);
                        self.run_on_action(OnAction::Peace, b, None, Some(a), events);
                    }
                    WorldEvent::ProvinceControllerChanged {
                        province,
                        old_controller,
                        new_controller,
                    } => {
                        let action = OnAction::ProvinceControllerChanged;
                        self.run_on_action(action, old_controller, Some(province), None, events);
                        if new_controller != old_controller {
                            self.run_on_action(action, new_controller, Some(province), None, events);
                        }
                    }
                    WorldEvent::RealmEliminated { realm } => {
                        self.run_on_action(OnAction::RealmEliminated, realm, None, None, events);
                    }
                    WorldEvent::ProvinceOwnerChanged { province, from, to } => {
                        let action = OnAction::ProvinceOwnerChanged;
                        self.run_on_action(action, from, Some(province), None, events);
                        if to != from {
                            self.run_on_action(action, to, Some(province), None, events);
                        }
                    }
                    _ => {}
                }
            }
            self.refresh_temporary_capitals(events, end);
            start = end;
        }
    }

    fn eval_realm(&self, scope: Bindings, expr: &Expr) -> Result<RealmId, String> {
        match crate::script::evaluate(self, expr, scope) {
            Ok(Value::Realm(r)) if r.0 != 0 => Ok(r),
            Ok(Value::Realm(_)) => Err("相手が none です".into()),
            Ok(v) => Err(format!("realm 以外の値 {}", self.format_value(v))),
            Err(e) => Err(e.to_string()),
        }
    }

    /// 日次処理: イベントの発火・解決と AI の決定 (モジュール説明を参照)。
    pub(crate) fn run_scripted(&mut self, events: &mut Vec<WorldEvent>) {
        if !self.scripted.present || self.match_outcome.is_some() {
            return;
        }
        let data = Arc::clone(&self.scripted);
        let today = self.clock.day_index();
        let realms: Vec<RealmId> = self
            .realms
            .iter()
            .filter(|r| {
                r.id.0 != 0 && r.parent.is_none() && !self.eliminated_realms.contains(&r.id)
            })
            .map(|r| r.id)
            .collect();
        // 1. 発火。この間に変わるのは保留中のイベント・発火の記録・乱数・診断・イベント列だけで、
        // 県の支配と部隊は変わらないので、Realm ごとの集計を使い回せる (2. 以降には渡さない)。
        let counts = OnceCell::new();
        for &realm in &realms {
            for (i, ev) in data.events.iter().enumerate() {
                let Some(trigger) = &ev.trigger else { continue };
                let i = i as u16;
                if self
                    .pending_events
                    .iter()
                    .any(|p| p.realm == realm && p.event == i)
                {
                    continue;
                }
                if let Some(&last) = self.event_fires.get(&(realm, i)) {
                    if ev.once || today < last + u64::from(ev.cooldown_days.max(1)) {
                        continue;
                    }
                }
                match self.eval_trigger(realm, trigger, &counts) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(reason) => {
                        self.effect_failed(realm, format!("event {} trigger", ev.id), reason, events);
                        continue;
                    }
                }
                if self.rng_mut().chance_permille(ev.chance_permille) {
                    self.fire_event(realm, i, events);
                }
            }
        }
        // 2. 解決
        let ids: Vec<u32> = self.pending_events.iter().map(|p| p.id).collect();
        for id in ids {
            let Some(pos) = self.pending_events.iter().position(|p| p.id == id) else {
                continue;
            };
            let p = self.pending_events[pos];
            let ev = &data.events[usize::from(p.event)];
            if self.ai_realms.contains(&p.realm) {
                let mut trace = AiChoiceTrace {
                    kind: "event",
                    id: ev.id.clone(),
                    candidates: Vec::new(),
                    chosen: None,
                };
                let mut best: Option<(Fixed, u8)> = None;
                for (k, o) in ev.options.iter().enumerate() {
                    let (w, reason) = match self.weight_of(p.realm, &o.weight) {
                        Ok(w) => (Some(w), None),
                        Err(e) => (None, Some(e)),
                    };
                    let score = w.unwrap_or(Fixed::MIN);
                    if best.is_none_or(|(b, _)| score > b) {
                        best = Some((score, k as u8));
                    }
                    trace.candidates.push(AiChoiceCandidate {
                        id: o.name.clone(),
                        weight: w,
                        usable: reason.is_none(),
                        reason,
                    });
                }
                let option = best.map_or(0, |(_, k)| k);
                trace.chosen = Some(ev.options[usize::from(option)].name.clone());
                self.push_choice_trace(p.realm, trace);
                self.resolve_pending(pos, option, false, events);
            } else if today >= p.day + u64::from(ev.timeout_days) {
                self.resolve_pending(pos, 0, true, events);
            }
        }
        // 3. AI の決定
        if data.decisions.is_empty() {
            return;
        }
        let ai: Vec<RealmId> = self
            .ai_realms
            .iter()
            .copied()
            .filter(|r| realms.contains(r))
            .collect();
        for realm in ai {
            if self.match_outcome.is_some() {
                break;
            }
            let tracing = self.ai_trace.is_some();
            let mut trace = AiChoiceTrace {
                kind: "decision",
                id: "decisions".into(),
                candidates: Vec::new(),
                chosen: None,
            };
            let mut best: Option<(Fixed, usize)> = None;
            for (k, d) in data.decisions.iter().enumerate() {
                if !self.decision_visible(realm, k) {
                    continue;
                }
                let check = self.decision_check(realm, k);
                let weight = match &check {
                    Ok(()) => self.weight_of(realm, &d.weight),
                    Err(e) => Err(e.clone()),
                };
                if let Ok(w) = weight {
                    if w > Fixed::ZERO && best.is_none_or(|(b, _)| w > b) {
                        best = Some((w, k));
                    }
                }
                if tracing {
                    trace.candidates.push(AiChoiceCandidate {
                        id: d.id.clone(),
                        weight: weight.as_ref().ok().copied(),
                        usable: check.is_ok(),
                        reason: weight.err(),
                    });
                }
            }
            if let Some((_, k)) = best {
                let id = data.decisions[k].id.clone();
                trace.chosen = Some(id.clone());
                match self.cmd_execute_decision(realm, &id) {
                    Ok((_, ev)) => events.extend(ev),
                    Err(e) => events.push(WorldEvent::AiCommandFailed {
                        realm,
                        reason: e.to_string(),
                    }),
                }
            }
            if tracing && !trace.candidates.is_empty() {
                self.push_choice_trace(realm, trace);
            }
        }
    }

    fn push_choice_trace(&mut self, realm: RealmId, trace: AiChoiceTrace) {
        let tag = self
            .realm(realm)
            .map_or_else(|| realm.0.to_string(), |r| r.tag.clone());
        let (tick, day) = (self.clock.tick, self.clock.day_index());
        let Some(log) = self.ai_trace.as_mut() else {
            return;
        };
        if let Some(entry) = log
            .iter_mut()
            .rev()
            .take_while(|e| e.day == day)
            .find(|e| e.realm == tag)
        {
            entry.choices.push(trace);
            return;
        }
        log.push(crate::ai::AiTraceEntry {
            tick,
            day,
            realm: tag,
            choices: vec![trace],
            ..Default::default()
        });
    }

    /// 決定と保留中のイベントの一覧 (コンソールの `decisions` と `gsg-cli` 用。`realm` 省略時は全陣営)。
    pub fn scripted_lines(&self, realm: Option<RealmId>) -> Vec<String> {
        let data = &self.scripted;
        if !data.present {
            return vec!["このシナリオには events.json がありません".to_string()];
        }
        let realms: Vec<RealmId> = match realm {
            Some(r) => vec![r],
            None => self
                .realms
                .iter()
                .filter(|r| r.id.0 != 0 && r.parent.is_none())
                .map(|r| r.id)
                .collect(),
        };
        let mut out = Vec::new();
        for r in realms {
            out.push(format!("{}:", self.realm_label(r)));
            for (k, d) in data.decisions.iter().enumerate() {
                if !self.decision_visible(r, k) {
                    continue;
                }
                let state = match self.decision_check(r, k) {
                    Ok(()) => "実行できる".to_string(),
                    Err(e) => e,
                };
                out.push(format!("  決定 {} 「{}」: {state}", d.id, d.name));
            }
            for p in self.pending_events.iter().filter(|p| p.realm == r) {
                let ev = &data.events[usize::from(p.event)];
                let opts: Vec<String> = ev
                    .options
                    .iter()
                    .enumerate()
                    .map(|(i, o)| format!("{i}={}", o.name))
                    .collect();
                out.push(format!(
                    "  保留 {} 「{}」 ({}): 選択肢 {} (choose {} {} <番号>)",
                    p.id,
                    ev.title,
                    ev.id,
                    opts.join(" / "),
                    self.realm(r).map_or("?", |x| x.tag.as_str()),
                    p.id
                ));
            }
        }
        out
    }

    /// `state_hash` に書く節 (`events.json` があるときだけ呼ばれる)。
    pub(crate) fn scripted_hash_bytes(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.decision_uses.len() as u64).to_le_bytes());
        for (&(r, d), &day) in &self.decision_uses {
            out.extend_from_slice(&r.0.to_le_bytes());
            out.extend_from_slice(&d.to_le_bytes());
            out.extend_from_slice(&day.to_le_bytes());
        }
        out.extend_from_slice(&(self.event_fires.len() as u64).to_le_bytes());
        for (&(r, e), &day) in &self.event_fires {
            out.extend_from_slice(&r.0.to_le_bytes());
            out.extend_from_slice(&e.to_le_bytes());
            out.extend_from_slice(&day.to_le_bytes());
        }
        out.extend_from_slice(&(self.pending_events.len() as u64).to_le_bytes());
        for p in &self.pending_events {
            out.extend_from_slice(&p.id.to_le_bytes());
            out.extend_from_slice(&p.realm.0.to_le_bytes());
            out.extend_from_slice(&p.event.to_le_bytes());
            out.extend_from_slice(&p.day.to_le_bytes());
        }
        out.extend_from_slice(&self.next_pending_event.to_le_bytes());
    }
}

#[cfg(test)]
#[path = "scripted_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "effects_tests.rs"]
mod effects_tests;
