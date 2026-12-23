//! 変数と式 (M4b-1)。
//!
//! # 変数スキーマ (Single Source of Truth)
//! 式から読める名前は「スコープ.フィールド」の形で、スコープは `global` / `realm` / `province` /
//! `state` / `unit` の 5 つ。フィールドは 3 種類あり、どれも同じ表 ([`Script::field`]) から引く。
//! - **組み込み** (`readonly`): `World` の既存のフィールドを直接読む (値を二重に持たない)。
//!   例: `realm.parent`・`realm.resource.main` (資源の量)・`province.controller`・`unit.strength`。
//! - **カスタム変数**: `data/variables.json` の `variables` で宣言する (型・`default`・`min`/`max`・
//!   `access`)。値は `World` の `BTreeMap` に持ち (既定値と同じ値は持たない)、`state_hash` と
//!   `WorldSave` の対象。書き換えは [`SimCommand::SetVariable`](crate::SimCommand::SetVariable) だけ。
//! - **式で定義する値** (`formulas`): 読むたびに式を評価する (`readonly`)。互いの参照は可、循環は
//!   ロード時にエラー (再帰禁止)。
//!
//! # 予約済みの名前空間
//! `resource.<id>` (資源の定義)・`realm.resource.<id>` (陣営の資源の量)・`unit_type.<id>`・
//! `terrain.<id>` は M4d で宣言する静的データの名前として予約する。M4b-1 の時点で使えるのは
//! 既定の資源 [`DEFAULT_RESOURCE_ID`] の量 `realm.resource.main` だけで、カスタム変数や式の名前には
//! 使えない。M7d-1 の `realm.project_done_count.<id>` (完了した回数) と `realm.project_active_count.<id>`
//! (進行中の数。[`crate::projects`]) も予約する。M7d-2 の `state.building.<id>`・`province.building.<id>`
//! (施設のレベル。[`crate::buildings`]) は、`buildings.json` があるときだけ予約する。
//!
//! # 型
//! スカラー型だけ: `Fixed` / `Bool` / `Token` (`'name'`。`tokens` で宣言したものだけ) /
//! 実体の参照 (`Realm`・`Province`・`State`・`Unit`)。文字列と浮動小数は無い。Token の ID は
//! 宣言を UTF-8 バイト順に並べて採番するので、ファイルでの記述順は ID と `state_hash` に影響しない。
//!
//! # 評価
//! 式はロード時に型付きの木 ([`Expr`]) にする。評価は [`EvalLimits::max_steps`] で打ち切り、
//! 0 除算・上限超過・桁あふれは黙って丸めずに [`EvalError`] を返す。
//! 集計は `sum(集合, 値)` / `count(集合, 条件)` / `any(集合, 条件)` / `all(集合, 条件)` /
//! `reduce(集合, 初期値, 値)` (値の中で `acc` が途中の結果)。集合は `realms` / `provinces` /
//! `states` / `units` で、各要素はそれぞれ `realm` / `province` / `state` / `unit` に束縛される。
//!
//! # 束縛名
//! `realm` / `province` / `state` / `unit` (束縛された実体)、`this` (起点の実体)、`acc` (`reduce` の途中)、
//! (M7c-1) `root` (効果の列を始めた陣営。集計で `realm` が変わっても変わらない) と `other` (戦争・講和の相手)。
//! `root` と `other` は [`Bindings`] にあるときだけ型付けで使える。
//! `this` は束縛のうち最も具体的なもの (unit → province → state → realm) で、`with`・`every`・`best` の内側で
//! `realm` を束縛し直しても、県が束縛されていれば県のまま。集計の中でも変わらない。
//!
//! # 数値と毎日の変化 (M7c-2)
//! `<スコープ>.stat.<id>` は `modifiers.json` の `stats` で宣言した数値で、修正値を合成した後の値を読む
//! ([`crate::modifiers`])。変数に `daily` (fixed の式) を書くと、日次処理の最初に今の値へ足し、`min`・`max` で
//! 止める。すべての変化を先に評価してから書き込むので、変数の順番で結果は変わらない。

mod compile;
mod data;
mod eval;
mod lexer;
mod parser;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::fixed::Fixed;
use crate::types::{ProvinceId, RealmId, StateId, UnitId};
use crate::world::World;

pub(crate) use compile::{Compiler, Expr, StaticRef};
pub(crate) use data::{check_range, install, install_deferred, DeferredInitial};
pub use data::{FormulaDef, InitialDef, VarDef, VariablesFile, VARIABLES_FILE};
pub(crate) use eval::{evaluate, evaluate_with_counts, RealmCounts};
pub use eval::EvalError;

/// M4b-1 の既定の資源の id (`realm.resource.main` で量を読む)。M4d で `resources.json` に宣言できる
/// ようにするまで、資源はこの 1 種だけ。
pub const DEFAULT_RESOURCE_ID: &str = "main";

/// 評価の上限の既定値 (1 回の評価で数える節の数)。
pub const DEFAULT_MAX_STEPS: u64 = 200_000;

/// Token の ID (宣言を UTF-8 バイト順に並べた添字)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TokenId(pub u32);

/// 値の型。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueType {
    Fixed,
    Bool,
    Token,
    Realm,
    Province,
    State,
    Unit,
}

impl ValueType {
    pub fn name(self) -> &'static str {
        match self {
            ValueType::Fixed => "fixed",
            ValueType::Bool => "bool",
            ValueType::Token => "token",
            ValueType::Realm => "realm",
            ValueType::Province => "province",
            ValueType::State => "state",
            ValueType::Unit => "unit",
        }
    }

    /// 実体の参照なら、そのスコープ。
    pub fn scope(self) -> Option<ScopeKind> {
        match self {
            ValueType::Realm => Some(ScopeKind::Realm),
            ValueType::Province => Some(ScopeKind::Province),
            ValueType::State => Some(ScopeKind::State),
            ValueType::Unit => Some(ScopeKind::Unit),
            _ => None,
        }
    }

    fn code(self) -> u8 {
        self as u8
    }
}

impl fmt::Display for ValueType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// 値。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Fixed(Fixed),
    Bool(bool),
    Token(TokenId),
    Realm(RealmId),
    Province(ProvinceId),
    State(StateId),
    Unit(UnitId),
}

impl Value {
    pub fn ty(self) -> ValueType {
        match self {
            Value::Fixed(_) => ValueType::Fixed,
            Value::Bool(_) => ValueType::Bool,
            Value::Token(_) => ValueType::Token,
            Value::Realm(_) => ValueType::Realm,
            Value::Province(_) => ValueType::Province,
            Value::State(_) => ValueType::State,
            Value::Unit(_) => ValueType::Unit,
        }
    }

    /// 決定論のための正規の並び (型の符号 + 中身)。`state_hash` と `data_hash` が使う。
    pub(crate) fn encode(self, out: &mut Vec<u8>) {
        out.push(self.ty().code());
        match self {
            Value::Fixed(v) => out.extend_from_slice(&v.raw().to_le_bytes()),
            Value::Bool(b) => out.push(u8::from(b)),
            Value::Token(t) => out.extend_from_slice(&t.0.to_le_bytes()),
            Value::Realm(r) => out.extend_from_slice(&r.0.to_le_bytes()),
            Value::Province(p) => out.extend_from_slice(&p.0.to_le_bytes()),
            Value::State(s) => out.extend_from_slice(&s.0.to_le_bytes()),
            Value::Unit(u) => out.extend_from_slice(&u.0.to_le_bytes()),
        }
    }

    /// 型の既定値 (`Fixed` 0・`false`・無所属・ID 0)。Token は宣言の先頭 (ID 0)。
    pub fn zero(ty: ValueType) -> Value {
        match ty {
            ValueType::Fixed => Value::Fixed(Fixed::ZERO),
            ValueType::Bool => Value::Bool(false),
            ValueType::Token => Value::Token(TokenId(0)),
            ValueType::Realm => Value::Realm(RealmId(0)),
            ValueType::Province => Value::Province(ProvinceId(0)),
            ValueType::State => Value::State(StateId(0)),
            ValueType::Unit => Value::Unit(UnitId(0)),
        }
    }
}

/// スコープ (フィールドの持ち主の種類)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    Global,
    Realm,
    Province,
    State,
    Unit,
}

impl ScopeKind {
    pub fn name(self) -> &'static str {
        match self {
            ScopeKind::Global => "global",
            ScopeKind::Realm => "realm",
            ScopeKind::Province => "province",
            ScopeKind::State => "state",
            ScopeKind::Unit => "unit",
        }
    }

    pub(crate) fn from_name(s: &str) -> Option<ScopeKind> {
        Some(match s {
            "global" => ScopeKind::Global,
            "realm" => ScopeKind::Realm,
            "province" => ScopeKind::Province,
            "state" => ScopeKind::State,
            "unit" => ScopeKind::Unit,
            _ => return None,
        })
    }
}

/// カスタム変数の値の持ち主。`Ord` は決定論的な保存順 (スコープ → ID)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ScopeKey {
    Global,
    Realm(RealmId),
    Province(ProvinceId),
    State(StateId),
}

impl ScopeKey {
    /// `scope` の ID `id` の実体 (`Global`・`Unit` は `None`)。
    pub(crate) fn of(scope: ScopeKind, id: u16) -> Option<Self> {
        match scope {
            ScopeKind::Realm => Some(ScopeKey::Realm(RealmId(id))),
            ScopeKind::State => Some(ScopeKey::State(StateId(id))),
            ScopeKind::Province => Some(ScopeKey::Province(ProvinceId(id))),
            ScopeKind::Global | ScopeKind::Unit => None,
        }
    }

    pub fn kind(self) -> ScopeKind {
        match self {
            ScopeKey::Global => ScopeKind::Global,
            ScopeKey::Realm(_) => ScopeKind::Realm,
            ScopeKey::Province(_) => ScopeKind::Province,
            ScopeKey::State(_) => ScopeKind::State,
        }
    }

    /// セーブとコマンドで使う数値の ID (`Global` は `None`)。
    pub fn id(self) -> Option<u32> {
        match self {
            ScopeKey::Global => None,
            ScopeKey::Realm(r) => Some(u32::from(r.0)),
            ScopeKey::Province(p) => Some(u32::from(p.0)),
            ScopeKey::State(s) => Some(u32::from(s.0)),
        }
    }

    pub(crate) fn encode(self, out: &mut Vec<u8>) {
        out.push(self.kind() as u8);
        if let Some(id) = self.id() {
            out.extend_from_slice(&id.to_le_bytes());
        }
    }
}

/// 書き換えの可否。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// 式から読め、`SetVariable` で書ける。
    #[default]
    Readwrite,
    /// 式から読めるが、ロード後は書けない (初期値は `initial` で与えられる)。
    Readonly,
    /// 式からは読めない (エンジンと開発者コマンド専用)。
    Internal,
}

impl Access {
    pub fn name(self) -> &'static str {
        match self {
            Access::Readwrite => "readwrite",
            Access::Readonly => "readonly",
            Access::Internal => "internal",
        }
    }
}

/// 組み込みのフィールド (World の既存の状態を読む)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Builtin {
    GlobalDay,
    GlobalTick,
    GlobalLandCount,
    RealmParent,
    RealmTop,
    RealmResourceMain,
    RealmLandCount,
    RealmSideLandCount,
    RealmStrength,
    RealmUnitCount,
    RealmIsTop,
    RealmIsAi,
    RealmEliminated,
    RealmWarCount,
    ProvinceController,
    ProvinceOwner,
    ProvinceState,
    ProvinceIsLand,
    ProvinceUnitCount,
    StateOwner,
    UnitOwner,
    UnitLocation,
    UnitStrength,
    UnitIsMoving,
    UnitInBattle,
    /// M4d: `realm.resource.<id>` (資源の添字。0 は既定の資源で `RealmResourceMain` と同じ)。
    RealmResource(u16),
    /// M4d: 部隊の種類の値。
    UnitAttack,
    UnitDefense,
    UnitMaxStrength,
    UnitSpeed,
    /// M4d: 土地の防御補正 (地形の `defender_bonus`。無ければ `rules.defender_bonus`)。
    ProvinceDefenderBonus,
    /// M5a: `province.tag.<tag>` (州タグの名前の添字)。
    ProvinceHasTag(u16),
    /// M5a: `realm.has_modifier.<id>` (修正値の番号)。
    RealmHasModifier(u16),
    /// M5a Step 3: `realm.free_land_count` (支配している陸地のうち戦闘の無いものの数。`spawn_units` が
    /// 部隊を置けるのは 1 以上のとき)。
    RealmFreeLandCount,
    /// M5a Step 4: `province.victory_points` (`provinces.json` の勝利点。無ければ 0)。
    ProvinceVictoryPoints,
    /// M5a Step 4: `province.is_temporary_capital` (その州がどこかの陣営の臨時首都か)。
    ProvinceIsTemporaryCapital,
    /// M5a Step 4: `realm.has_temporary_capital` (その陣営に臨時首都があるか)。
    RealmHasTemporaryCapital,
    /// 今の首都の州 (無ければ `ProvinceId(0)`)。
    RealmCapital,
    /// M6: `realm.ally_count` (陣営の同盟の数。最上位でない Realm と無所属は 0)。
    RealmAllyCount,
    /// M6: `realm.coalition_target` (陣営 (最上位) が加わっている包囲網の標的。無ければ `RealmId(0)`)。
    RealmCoalitionTarget,
    /// M7c-1: `state.victory_points` (ステートに属する県の勝利点の合計)。
    StateVictoryPoints,
    /// M7c-2: `state.controller` (ステートの支配国。[`World::state_controller`])。
    StateController,
    /// M7c-2: `state.has_modifier.<id>` (ステートの修正値の番号)。
    StateHasModifier(u16),
    /// M7c-2: `province.has_modifier.<id>` (県の修正値の番号)。
    ProvinceHasModifier(u16),
    /// M7d-1: `realm.project_done_count.<id>` (その陣営が完了した回数。プロジェクトの番号)。
    RealmProjectDoneCount(u16),
    /// M7d-1: `realm.project_active_count.<id>` (その陣営が進めている数。プロジェクトの番号)。
    RealmProjectActiveCount(u16),
    /// M7d-2: `state.building.<id>` (ステートの施設のレベル。施設の番号)。
    StateBuilding(u16),
    /// M7d-2: `province.building.<id>` (県の施設のレベル。施設の番号)。
    ProvinceBuilding(u16),
}

/// 組み込みのフィールドの表 (スコープ・名前・型・中身)。ここが組み込み状態の唯一の登録先。
pub(crate) const BUILTINS: &[(ScopeKind, &str, ValueType, Builtin)] = &[
    (ScopeKind::Global, "day", ValueType::Fixed, Builtin::GlobalDay),
    (ScopeKind::Global, "tick", ValueType::Fixed, Builtin::GlobalTick),
    (ScopeKind::Global, "land_count", ValueType::Fixed, Builtin::GlobalLandCount),
    (ScopeKind::Realm, "parent", ValueType::Realm, Builtin::RealmParent),
    (ScopeKind::Realm, "top", ValueType::Realm, Builtin::RealmTop),
    (ScopeKind::Realm, "resource.main", ValueType::Fixed, Builtin::RealmResourceMain),
    (ScopeKind::Realm, "land_count", ValueType::Fixed, Builtin::RealmLandCount),
    (ScopeKind::Realm, "side_land_count", ValueType::Fixed, Builtin::RealmSideLandCount),
    (ScopeKind::Realm, "strength", ValueType::Fixed, Builtin::RealmStrength),
    (ScopeKind::Realm, "unit_count", ValueType::Fixed, Builtin::RealmUnitCount),
    (ScopeKind::Realm, "is_top", ValueType::Bool, Builtin::RealmIsTop),
    (ScopeKind::Realm, "is_ai", ValueType::Bool, Builtin::RealmIsAi),
    (ScopeKind::Realm, "eliminated", ValueType::Bool, Builtin::RealmEliminated),
    (ScopeKind::Realm, "war_count", ValueType::Fixed, Builtin::RealmWarCount),
    (ScopeKind::Province, "controller", ValueType::Realm, Builtin::ProvinceController),
    (ScopeKind::Province, "owner", ValueType::Realm, Builtin::ProvinceOwner),
    (ScopeKind::Province, "state", ValueType::State, Builtin::ProvinceState),
    (ScopeKind::Province, "is_land", ValueType::Bool, Builtin::ProvinceIsLand),
    (ScopeKind::Province, "unit_count", ValueType::Fixed, Builtin::ProvinceUnitCount),
    (ScopeKind::State, "owner", ValueType::Realm, Builtin::StateOwner),
    (ScopeKind::Unit, "owner", ValueType::Realm, Builtin::UnitOwner),
    (ScopeKind::Unit, "location", ValueType::Province, Builtin::UnitLocation),
    (ScopeKind::Unit, "strength", ValueType::Fixed, Builtin::UnitStrength),
    (ScopeKind::Unit, "is_moving", ValueType::Bool, Builtin::UnitIsMoving),
    (ScopeKind::Unit, "in_battle", ValueType::Bool, Builtin::UnitInBattle),
    (ScopeKind::Unit, "attack", ValueType::Fixed, Builtin::UnitAttack),
    (ScopeKind::Unit, "defense", ValueType::Fixed, Builtin::UnitDefense),
    (ScopeKind::Unit, "max_strength", ValueType::Fixed, Builtin::UnitMaxStrength),
    (ScopeKind::Unit, "speed", ValueType::Fixed, Builtin::UnitSpeed),
    (ScopeKind::Province, "defender_bonus", ValueType::Fixed, Builtin::ProvinceDefenderBonus),
    (ScopeKind::Realm, "free_land_count", ValueType::Fixed, Builtin::RealmFreeLandCount),
    (ScopeKind::Province, "victory_points", ValueType::Fixed, Builtin::ProvinceVictoryPoints),
    (ScopeKind::Province, "is_temporary_capital", ValueType::Bool, Builtin::ProvinceIsTemporaryCapital),
    (ScopeKind::Realm, "has_temporary_capital", ValueType::Bool, Builtin::RealmHasTemporaryCapital),
    (ScopeKind::Realm, "capital", ValueType::Province, Builtin::RealmCapital),
    (ScopeKind::Realm, "ally_count", ValueType::Fixed, Builtin::RealmAllyCount),
    (ScopeKind::Realm, "coalition_target", ValueType::Realm, Builtin::RealmCoalitionTarget),
    (ScopeKind::State, "victory_points", ValueType::Fixed, Builtin::StateVictoryPoints),
    (ScopeKind::State, "controller", ValueType::Realm, Builtin::StateController),
];

/// 予約済みの名前空間の先頭 (カスタム変数・式の名前に使えない)。
pub(crate) const RESERVED_ROOTS: &[&str] =
    &[
        "resource",
        "unit_type",
        "terrain",
        "tag",
        "has_modifier",
        "stat",
        "project_done_count",
        "project_active_count",
    ];

/// フィールドの中身の出どころ。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FieldSrc {
    Builtin(Builtin),
    /// カスタム変数 (`Script::vars` の添字)。
    Var(u32),
    /// 式で定義する値 (`Script::formulas` の添字)。
    Formula(u32),
    /// M7c-2: シナリオが宣言した数値 (`Modifiers::stats` の添字。修正値を合成した後の値)。
    Stat(u16),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct FieldInfo {
    pub ty: ValueType,
    pub src: FieldSrc,
    pub access: Access,
}

/// カスタム変数の宣言 (検証済み)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VarDecl {
    /// `realm.morale` のような完全な名前。
    pub name: String,
    pub scope: ScopeKind,
    /// スコープを除いた名前 (`morale`)。
    pub field: String,
    pub ty: ValueType,
    pub default: Value,
    pub min: Option<Fixed>,
    pub max: Option<Fixed>,
    pub access: Access,
}

/// 式で定義する値 (検証済み)。
#[derive(Clone, Debug)]
pub struct Formula {
    pub name: String,
    pub scope: ScopeKind,
    pub field: String,
    pub ty: ValueType,
    /// 元の式 (`data_hash` と表示用)。
    pub source: String,
    pub(crate) expr: Expr,
}

/// M7c-2: 変数の毎日の自動変化 (`variables[].daily`)。日次処理の最初に、今の値に足す。
#[derive(Clone, Debug)]
pub(crate) struct DailyChange {
    /// `Script::vars` の添字 (`fixed` 型)。
    pub var: u32,
    /// 元の式 (`data_hash` 用)。
    pub source: String,
    pub expr: Expr,
}

/// 初期値の割り当て (検証済み)。ロード時に `World` の変数ストアへ入れる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitialAssign {
    pub var: u32,
    pub target: ScopeKey,
    pub value: Value,
    pub source: String,
}

/// 評価の上限。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct EvalLimits {
    pub max_steps: u64,
}

impl Default for EvalLimits {
    fn default() -> Self {
        Self {
            max_steps: DEFAULT_MAX_STEPS,
        }
    }
}

/// 変数スキーマ・Token の表・式で定義する値 (静的データ。`data/variables.json` から作る)。
///
/// `variables.json` が無いシナリオでも組み込みのフィールドは使える (`present == false`)。
#[derive(Clone, Debug, Default)]
pub struct Script {
    /// `variables.json` があったか (`data_hash` に書くかどうか)。
    pub(crate) present: bool,
    /// Token の名前 (UTF-8 バイト順。添字が `TokenId`)。
    pub(crate) tokens: Vec<String>,
    pub(crate) vars: Vec<VarDecl>,
    pub(crate) formulas: Vec<Formula>,
    pub(crate) initial: Vec<InitialAssign>,
    /// (スコープ, フィールド名) → カスタム変数か式の添字。
    pub(crate) custom: BTreeMap<(ScopeKind, String), FieldSrc>,
    pub(crate) limits: EvalLimits,
    /// M4d: 既定以外の資源の id (`resources.json` の 2 つ目からの順。`realm.resource.<id>` を引く)。
    /// 静的データの写しで、`data_hash` には `catalog` として別に書く。
    pub(crate) resource_ids: Vec<String>,
    /// M5a: 州タグの名前 (`World::tag_names` の写し。`province.tag.<tag>` を引く)。
    pub(crate) tag_ids: Vec<String>,
    /// M5a: 修正値の id (`Modifiers::modifiers` の順の写し。`realm.has_modifier.<id>` を引く)。
    pub(crate) modifier_ids: Vec<String>,
    /// M7c-2: 修正値のスコープ (`modifier_ids` と同じ順)。
    pub(crate) modifier_scopes: Vec<ScopeKind>,
    /// M7c-2: 宣言された数値のスコープと id (`Modifiers::stats` の順の写し。`<スコープ>.stat.<id>` を引く)。
    pub(crate) stat_ids: Vec<(ScopeKind, String)>,
    /// M7c-2: 変数の毎日の自動変化 (変数の宣言順)。
    pub(crate) daily: Vec<DailyChange>,
    /// M7d-1: プロジェクトの id (昇順。添字がプロジェクトの番号。`realm.project_done_count.<id>` などを引く)。
    pub(crate) project_ids: Vec<String>,
    /// M7d-2: 施設のスコープと id (`Buildings::buildings` の順の写し。`<スコープ>.building.<id>` を引く)。
    pub(crate) building_ids: Vec<(ScopeKind, String)>,
}

impl Script {
    pub fn tokens(&self) -> &[String] {
        &self.tokens
    }

    pub fn token_id(&self, name: &str) -> Option<TokenId> {
        self.tokens
            .binary_search_by(|t| t.as_bytes().cmp(name.as_bytes()))
            .ok()
            .map(|i| TokenId(i as u32))
    }

    pub fn token_name(&self, id: TokenId) -> Option<&str> {
        self.tokens.get(id.0 as usize).map(String::as_str)
    }

    pub fn variables(&self) -> &[VarDecl] {
        &self.vars
    }

    pub fn formulas(&self) -> &[Formula] {
        &self.formulas
    }

    pub fn limits(&self) -> EvalLimits {
        self.limits
    }

    /// 完全な名前 (`realm.morale`) からカスタム変数を引く。
    pub fn variable_index(&self, name: &str) -> Option<u32> {
        let (scope, field) = name.split_once('.')?;
        match self.custom.get(&(ScopeKind::from_name(scope)?, field.to_string())) {
            Some(FieldSrc::Var(i)) => Some(*i),
            _ => None,
        }
    }

    fn project_index(&self, id: &str) -> Option<u16> {
        self.project_ids.binary_search_by(|p| p.as_str().cmp(id)).ok().map(|k| k as u16)
    }

    /// フィールドの表を引く (組み込み → カスタム変数・式の順。両者の名前は重ならない)。
    pub(crate) fn field(&self, scope: ScopeKind, name: &str) -> Option<FieldInfo> {
        if let Some(&(_, _, ty, b)) = BUILTINS.iter().find(|(s, n, _, _)| *s == scope && *n == name) {
            return Some(FieldInfo {
                ty,
                src: FieldSrc::Builtin(b),
                access: Access::Readonly,
            });
        }
        let flag = |src: Builtin| FieldInfo {
            ty: ValueType::Bool,
            src: FieldSrc::Builtin(src),
            access: Access::Readonly,
        };
        if scope == ScopeKind::Province {
            if let Some(tag) = name.strip_prefix("tag.") {
                if let Ok(k) = self.tag_ids.binary_search_by(|t| t.as_str().cmp(tag)) {
                    return Some(flag(Builtin::ProvinceHasTag(k as u16)));
                }
            }
        }
        if let Some(id) = name.strip_prefix("has_modifier.") {
            let found = self
                .modifier_ids
                .iter()
                .zip(&self.modifier_scopes)
                .position(|(m, &s)| m == id && s == scope);
            if let Some(k) = found {
                let k = k as u16;
                return match scope {
                    ScopeKind::Realm => Some(flag(Builtin::RealmHasModifier(k))),
                    ScopeKind::State => Some(flag(Builtin::StateHasModifier(k))),
                    ScopeKind::Province => Some(flag(Builtin::ProvinceHasModifier(k))),
                    ScopeKind::Global | ScopeKind::Unit => None,
                };
            }
        }
        if let Some(id) = name.strip_prefix("stat.") {
            if let Some(k) = self.stat_ids.iter().position(|(s, m)| *s == scope && m == id) {
                return Some(FieldInfo {
                    ty: ValueType::Fixed,
                    src: FieldSrc::Stat(k as u16),
                    access: Access::Readonly,
                });
            }
        }
        if let Some(id) = name.strip_prefix("building.") {
            if let Some(k) = self.building_ids.iter().position(|(s, b)| *s == scope && b == id) {
                let k = k as u16;
                let src = if scope == ScopeKind::State { Builtin::StateBuilding(k) } else { Builtin::ProvinceBuilding(k) };
                return Some(FieldInfo {
                    ty: ValueType::Fixed,
                    src: FieldSrc::Builtin(src),
                    access: Access::Readonly,
                });
            }
        }
        if scope == ScopeKind::Realm {
            if let Some(id) = name.strip_prefix("resource.") {
                if let Some(k) = self.resource_ids.iter().position(|r| r == id) {
                    return Some(FieldInfo {
                        ty: ValueType::Fixed,
                        src: FieldSrc::Builtin(Builtin::RealmResource(k as u16 + 1)),
                        access: Access::Readonly,
                    });
                }
            }
            let project = if let Some(id) = name.strip_prefix("project_done_count.") {
                self.project_index(id).map(Builtin::RealmProjectDoneCount)
            } else if let Some(id) = name.strip_prefix("project_active_count.") {
                self.project_index(id).map(Builtin::RealmProjectActiveCount)
            } else {
                None
            };
            if let Some(b) = project {
                return Some(FieldInfo {
                    ty: ValueType::Fixed,
                    src: FieldSrc::Builtin(b),
                    access: Access::Readonly,
                });
            }
        }
        match self.custom.get(&(scope, name.to_string()))? {
            &FieldSrc::Var(i) => {
                let v = &self.vars[i as usize];
                Some(FieldInfo {
                    ty: v.ty,
                    src: FieldSrc::Var(i),
                    access: v.access,
                })
            }
            &FieldSrc::Formula(i) => Some(FieldInfo {
                ty: self.formulas[i as usize].ty,
                src: FieldSrc::Formula(i),
                access: Access::Readonly,
            }),
            FieldSrc::Builtin(_) | FieldSrc::Stat(_) => None,
        }
    }

    /// `data_hash` に書く正規の並び (`variables.json` があるときだけ呼ばれる)。
    pub(crate) fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let str = |out: &mut Vec<u8>, s: &str| {
            out.extend_from_slice(&(s.len() as u64).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        };
        let opt = |out: &mut Vec<u8>, v: Option<Fixed>| match v {
            Some(v) => {
                out.push(1);
                out.extend_from_slice(&v.raw().to_le_bytes());
            }
            None => out.push(0),
        };
        out.extend_from_slice(&(self.tokens.len() as u64).to_le_bytes());
        for t in &self.tokens {
            str(&mut out, t);
        }
        out.extend_from_slice(&(self.vars.len() as u64).to_le_bytes());
        for v in &self.vars {
            str(&mut out, &v.name);
            out.push(v.ty.code());
            v.default.encode(&mut out);
            opt(&mut out, v.min);
            opt(&mut out, v.max);
            out.push(v.access as u8);
        }
        out.extend_from_slice(&(self.formulas.len() as u64).to_le_bytes());
        for f in &self.formulas {
            str(&mut out, &f.name);
            out.push(f.ty.code());
            str(&mut out, &f.source);
        }
        out.extend_from_slice(&(self.initial.len() as u64).to_le_bytes());
        for a in &self.initial {
            out.extend_from_slice(&a.var.to_le_bytes());
            a.target.encode(&mut out);
            a.value.encode(&mut out);
        }
        out.extend_from_slice(&self.limits.max_steps.to_le_bytes());
        // M7c-2: 毎日の自動変化は、書いたときだけ (書かないシナリオの `data_hash` を変えない)。
        if !self.daily.is_empty() {
            str(&mut out, "daily");
            out.extend_from_slice(&(self.daily.len() as u64).to_le_bytes());
            for d in &self.daily {
                out.extend_from_slice(&d.var.to_le_bytes());
                str(&mut out, &d.source);
            }
        }
        out
    }
}

/// 式の失敗 (名前・型の誤りか、評価の失敗)。
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ScriptError {
    #[error("式の誤り / invalid expression: {0}")]
    Compile(String),
    #[error("式の評価に失敗しました / evaluation failed: {0}")]
    Eval(#[from] EvalError),
}

/// 評価のときにどの実体を `realm` などに束縛するか。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings {
    pub realm: Option<RealmId>,
    pub province: Option<ProvinceId>,
    pub state: Option<StateId>,
    pub unit: Option<UnitId>,
    /// M7c-1: 効果の列を始めた陣営 (`root`)。`with` や集計で `realm` が変わっても変わらない。
    pub root: Option<RealmId>,
    /// M7c-1: 戦争・講和の相手 (`other`。`on_war_declared` と `on_peace`)。M7d-1: 相手国が対象のプロジェクトでは、その相手国。
    pub other: Option<RealmId>,
}

impl Bindings {
    /// `realm` を束縛する (`root` も同じ陣営にする)。
    pub fn realm(r: RealmId) -> Self {
        Self {
            realm: Some(r),
            root: Some(r),
            ..Self::default()
        }
    }

    pub(crate) fn for_key(key: ScopeKey) -> Self {
        let mut b = Self::default();
        match key {
            ScopeKey::Global => {}
            ScopeKey::Realm(r) => b.realm = Some(r),
            ScopeKey::Province(p) => b.province = Some(p),
            ScopeKey::State(s) => b.state = Some(s),
        }
        b
    }
}

impl World {
    /// 変数スキーマと式の定義 (静的データ)。
    pub fn script(&self) -> &Script {
        &self.script
    }

    /// 式を型付けして評価する (開発者コンソールの `eval` と `gsg-cli eval` が使う)。
    pub fn eval_expr(&self, src: &str, bindings: Bindings) -> Result<Value, ScriptError> {
        let expr = compile::compile_standalone(&self.script, self, src, bindings)?;
        Ok(eval::evaluate(self, &expr, bindings)?)
    }

    /// 式で定義する値 `name` (`realm.power` のような完全な名前) を、持ち主 `owner` について評価する。
    pub fn formula_value(&self, name: &str, owner: Option<Value>) -> Result<Value, ScriptError> {
        let (scope, field) = name
            .split_once('.')
            .ok_or_else(|| ScriptError::Compile(format!("`{name}` は「スコープ.フィールド」の形ではありません")))?;
        let kind = ScopeKind::from_name(scope)
            .ok_or_else(|| ScriptError::Compile(format!("スコープ `{scope}` はありません")))?;
        match self.script.custom.get(&(kind, field.to_string())) {
            Some(&FieldSrc::Formula(i)) => Ok(eval::evaluate_formula(self, i, owner)?),
            _ => Err(ScriptError::Compile(format!("式で定義する値 `{name}` はありません"))),
        }
    }

    /// カスタム変数の現在値 (未設定なら既定値)。
    pub fn variable_value(&self, var: u32, key: ScopeKey) -> Option<Value> {
        let decl = self.script.vars.get(var as usize)?;
        Some(
            self.variables
                .get(&(var, key))
                .copied()
                .unwrap_or(decl.default),
        )
    }

    /// 既定値と違う値を持つカスタム変数 (動的状態。`(変数, 持ち主)` 昇順)。
    pub fn variables(&self) -> &BTreeMap<(u32, ScopeKey), Value> {
        &self.variables
    }

    /// M7c-2: カスタム変数の値を入れる (検証は呼び出し側。既定値と同じ値は持たない)。
    pub(crate) fn store_variable(&mut self, var: u32, key: ScopeKey, value: Value) {
        if value == self.script.vars[var as usize].default {
            self.variables.remove(&(var, key));
        } else {
            self.variables.insert((var, key), value);
        }
    }

    /// 値を人の読める形にする (Realm はタグ、Token は名前)。
    pub fn format_value(&self, v: Value) -> String {
        match v {
            Value::Fixed(x) => x.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Token(t) => format!("'{}'", self.script.token_name(t).unwrap_or("?")),
            Value::Realm(r) if r.0 == 0 => "none".to_string(),
            Value::Realm(r) => format!("@{}", self.realm(r).map_or("?", |x| x.tag.as_str())),
            Value::Province(p) => format!("province {}", p.0),
            Value::State(s) => format!("state {}", s.0),
            Value::Unit(u) => format!("unit {}", u.0),
        }
    }

    /// `variables.json` の初期値を変数ストアに入れる (ロード時)。
    pub(crate) fn init_variables(&mut self) {
        self.variables.clear();
        for a in &self.script.initial {
            let default = self.script.vars[a.var as usize].default;
            if a.value != default {
                self.variables.insert((a.var, a.target), a.value);
            } else {
                self.variables.remove(&(a.var, a.target));
            }
        }
    }

    /// `SetVariable` の本体: `variable` (完全な名前) の `target` の値を、`value` (式) の評価結果にする。
    pub(crate) fn cmd_set_variable(
        &mut self,
        variable: &str,
        target: Option<u32>,
        value: &str,
    ) -> Result<String, String> {
        let (var, key) = self.resolve_variable_target(variable, target)?;
        let decl = self.script.vars[var as usize].clone();
        if decl.access == Access::Readonly {
            return Err(format!("`{variable}` は readonly なので書き換えられません"));
        }
        let bindings = Bindings::for_key(key);
        let expr = compile::compile_standalone(&self.script, self, value, bindings)
            .map_err(|e| e.to_string())?;
        if expr.ty() != decl.ty {
            return Err(format!(
                "`{variable}` は {} 型ですが、値は {} 型です",
                decl.ty,
                expr.ty()
            ));
        }
        let v = eval::evaluate(self, &expr, bindings).map_err(|e| e.to_string())?;
        data::check_range(&decl, v)?;
        if v == decl.default {
            self.variables.remove(&(var, key));
        } else {
            self.variables.insert((var, key), v);
        }
        Ok(format!("{variable} = {}", self.format_value(v)))
    }

    /// 変数名と持ち主の ID を検証して引く (コマンドとセーブの読み込みが使う)。
    pub(crate) fn resolve_variable_target(
        &self,
        variable: &str,
        target: Option<u32>,
    ) -> Result<(u32, ScopeKey), String> {
        let Some(var) = self.script.variable_index(variable) else {
            if let Some((scope, field)) = variable.split_once('.') {
                if let Some(kind) = ScopeKind::from_name(scope) {
                    if self.script.field(kind, field).is_some() {
                        return Err(format!(
                            "`{variable}` は組み込みの状態か式で定義する値 (readonly) なので代入できません"
                        ));
                    }
                }
            }
            return Err(format!("カスタム変数 `{variable}` は宣言されていません"));
        };
        let scope = self.script.vars[var as usize].scope;
        let key = data::scope_key(self, scope, target)?;
        Ok((var, key))
    }
}
