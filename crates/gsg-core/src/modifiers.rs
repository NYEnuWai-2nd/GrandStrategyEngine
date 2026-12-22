//! M5a: 修正値レイヤー (`data/modifiers.json`)・州タグ・合成式・内訳。
//!
//! # データ
//! 任意のファイル `data/modifiers.json` ([`MODIFIERS_FILE`])。無いシナリオでは何も変わらず、
//! `data_hash`・`state_hash`・セーブの形も変わらない。
//!
//! ```json
//! {
//!   "modifiers": [
//!     { "id": "capital", "name": "modifier.capital",
//!       "effects": [ { "target": "resource_income", "add": 2 } ] },
//!     { "id": "capital_lost",
//!       "effects": [ { "target": "unit_attack", "mult": -0.25 },
//!                    { "target": "unit_defense", "mult": -0.25 } ] }
//!   ],
//!   "province_tags": { "capital": ["capital"], "metropolis": ["metropolis"] },
//!   "bounds": { "unit_speed": { "min": 0.1 } }
//! }
//! ```
//!
//! - `modifiers`: `id` (英小文字の id)・`name` (表示名のキー。省略時は `modifier.<id>`)・`effects`
//!   (対象数値 `target`、`add` か `mult` のどちらか 1 つ、`resource_income` / `recruit_cost` だけ `resource`。
//!   `resource` を省略したら既定の資源)。
//! - `province_tags`: 州タグ → 静的な修正値の id の列。そのタグを持つ州 (`provinces.json` の任意 `tags`) を
//!   **直接支配している** Realm に、州 1 つにつき 1 回ずつ寄与する。どのタグが首都かは Rust に書かない。
//!   予約名 `@temporary_capital` ([`crate::capitals::TEMPORARY_CAPITAL_KEY`]) は「臨時首都」で、臨時首都を
//!   持つ陣営に 1 回寄与する (M5a Step 4。`rules.capital_tag` が必要)。
//! - `bounds`: 対象数値ごとの `min` / `max` (省略時は `min` 0・`max` なし)。
//!
//! # 対象数値 ([`ModifierKind`]) と基礎値
//! | 対象 | 基礎値 | 適用先 |
//! | --- | --- | --- |
//! | `unit_attack` / `unit_defense` | 部隊の種類の `attack` / `defense` | 部隊の所有者 (直接の owner) |
//! | `unit_speed` | 部隊の種類の `speed` | 部隊の所有者 |
//! | `resource_income` | その資源の 1 日の収入 (陸地を支配していなければ 0 のまま) | 支配者 |
//! | `recruit_cost` | 部隊の種類のその資源の編成費用 | 編成する Realm |
//! | `reinforce_rate` | `rules.recovery_per_day` | 部隊の所有者 |
//!
//! # 合成式
//! `final = clamp((base + Σadd) × max(0, 1 + Σmult), min, max)` (`Fixed`)。寄与が 1 つも無いときは
//! `base` をそのまま返す (修正値を使わないシナリオの挙動を変えないため)。足し合わせの順は
//! **出典の順**: 修正値の id 昇順、同じ修正値なら動的な付与 → 臨時首都 → 州 ID 昇順の静的な寄与
//! ([`World::modifier_breakdown`] の並びと同じ)。
//!
//! # ステートと県・式の強さ・条件・宣言する数値 (M7c-2)
//! 修正値の `scope` (`realm` 既定・`state`・`province`) は付ける先。広いほうから狭いほうにだけ効く。
//! `add`・`mult` には式も書け、`when` (bool の式) を書いた修正値は、付け外しなしで条件を満たす実体すべてに効く。
//! `stats` でシナリオが数値を宣言し、`target` に `stat.<id>` と書く。式の値は日次処理の最初に 1 回だけ評価して
//! 保持する。詳しくは [`crate::stats`]。
//!
//! # 施設の効果 (M7d-2)
//! 施設 ([`crate::buildings`]) の効果は、修正値の列の末尾に足した「場所の修正値」として同じ計算に入る。
//! 付け外しの代わりに施設のレベルが 1 以上の場所で効き、強さは「1 レベルあたりの強さ × レベル」。
//!
//! # 動的な修正値
//! 陣営の修正値は `(陣営, 修正値)` → `(出典, 期限の日)` を ID 昇順の `BTreeMap` に持つ
//! (`state_hash` と `WorldSave` の対象)。効果 `add_modifier { id, days? }` で付ける (同じ修正値が既にあれば
//! 期限と出典を上書きする)、`remove_modifier { id }` で外す。期限つきのものは日次処理の最初に
//! `day_index >= until_day` で外れる ([`WorldEvent::ModifierRemoved`] の `expired: true`)。
//! ステートと県の修正値は `World::place_modifiers` に分けて持ち、[`WorldEvent::PlaceModifierAdded`]・
//! [`WorldEvent::PlaceModifierRemoved`] を出す (M7c-2)。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::catalog::{is_valid_id, ResourceId, UnitTypeId};
use crate::fixed::Fixed;
use crate::script::{Expr, ScopeKey, ScopeKind};
use crate::stats::{Stat, StatDef, StatId, StrengthDef, STAT_TARGET_PREFIX};
use crate::types::{ModifierPlace, ProvinceId, RealmId, Unit, WorldEvent};
use crate::world::World;

/// 修正値の定義ファイル (アセットからの相対パス)。
pub const MODIFIERS_FILE: &str = "data/modifiers.json";
/// 修正値の数の上限。
pub const MAX_MODIFIERS: usize = 4096;
/// 1 つの修正値の効果の数の上限。
pub const MAX_MODIFIER_EFFECTS: usize = 32;
/// 1 つの州のタグの数の上限。
pub const MAX_PROVINCE_TAGS: usize = 16;
/// `add_modifier` の `days` の上限 (約 2700 年)。
pub const MAX_MODIFIER_DAYS: u32 = 1_000_000;

/// 修正値の対象数値の種類 (M5a の 6 種と、M7c-2 でシナリオが宣言する数値)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModifierKind {
    UnitAttack,
    UnitDefense,
    UnitSpeed,
    ResourceIncome,
    RecruitCost,
    ReinforceRate,
    /// M7c-2: `stats` で宣言した数値。
    Stat(StatId),
}

impl ModifierKind {
    /// 組み込みの 6 種 (宣言した数値は含まない)。
    pub const ALL: [ModifierKind; 6] = [
        ModifierKind::UnitAttack,
        ModifierKind::UnitDefense,
        ModifierKind::UnitSpeed,
        ModifierKind::ResourceIncome,
        ModifierKind::RecruitCost,
        ModifierKind::ReinforceRate,
    ];

    /// JSON での名前 (`unit_attack` など。宣言した数値は id によらず `stat`)。
    pub const fn name(self) -> &'static str {
        match self {
            ModifierKind::UnitAttack => "unit_attack",
            ModifierKind::UnitDefense => "unit_defense",
            ModifierKind::UnitSpeed => "unit_speed",
            ModifierKind::ResourceIncome => "resource_income",
            ModifierKind::RecruitCost => "recruit_cost",
            ModifierKind::ReinforceRate => "reinforce_rate",
            ModifierKind::Stat(_) => "stat",
        }
    }

    pub fn from_name(name: &str) -> Option<ModifierKind> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }

    /// 資源を指定できる対象か (`resource_income` / `recruit_cost`)。
    pub const fn takes_resource(self) -> bool {
        matches!(self, ModifierKind::ResourceIncome | ModifierKind::RecruitCost)
    }

    /// 組み込みの種類の添字 (宣言した数値は `None`)。
    const fn builtin_index(self) -> Option<usize> {
        Some(match self {
            ModifierKind::UnitAttack => 0,
            ModifierKind::UnitDefense => 1,
            ModifierKind::UnitSpeed => 2,
            ModifierKind::ResourceIncome => 3,
            ModifierKind::RecruitCost => 4,
            ModifierKind::ReinforceRate => 5,
            ModifierKind::Stat(_) => return None,
        })
    }
}

/// 対象数値 (種類と資源。資源を取らない種類の `resource` は常に既定の資源)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct ModifierTarget {
    pub kind: ModifierKind,
    pub resource: ResourceId,
}

impl ModifierTarget {
    /// 資源を取らない対象 (資源を取る対象なら既定の資源)。
    pub const fn new(kind: ModifierKind) -> Self {
        Self {
            kind,
            resource: ResourceId::MAIN,
        }
    }

    /// 資源つきの対象 (`resource_income` / `recruit_cost`)。資源を取らない種類では資源を無視する。
    pub const fn with_resource(kind: ModifierKind, resource: ResourceId) -> Self {
        Self {
            kind,
            resource: if kind.takes_resource() {
                resource
            } else {
                ResourceId::MAIN
            },
        }
    }
}

// ---- ファイルの形 ----

/// `data/modifiers.json` の中身。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModifiersFile {
    #[serde(default)]
    pub modifiers: Vec<ModifierDef>,
    /// 州タグ → 修正値の id の列。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub province_tags: BTreeMap<String, Vec<String>>,
    /// 対象数値の名前 → 下限・上限。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bounds: BTreeMap<String, BoundsDef>,
    /// M7c-2: シナリオが宣言する数値。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stats: Vec<StatDef>,
}

fn is_realm_scope(s: &ScopeKind) -> bool {
    *s == ScopeKind::Realm
}

fn default_scope() -> ScopeKind {
    ScopeKind::Realm
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModifierDef {
    pub id: String,
    /// 表示名のキー (省略時は `modifier.<id>`)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// M7c-2: 付ける先 (`realm` 既定・`state`・`province`)。
    #[serde(default = "default_scope", skip_serializing_if = "is_realm_scope")]
    pub scope: ScopeKind,
    /// M7c-2: 条件 (bool の式)。書くと、付け外しなしで条件を満たす実体すべてに効く。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    pub effects: Vec<ModifierEffectDef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModifierEffectDef {
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add: Option<StrengthDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mult: Option<StrengthDef>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundsDef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<Fixed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<Fixed>,
}

// ---- 検証済みの形 ----

/// 効果 1 つ (検証済み。`add` と `mult` の片方は 0)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ModifierEffect {
    pub target: ModifierTarget,
    /// 定数の強さ (式で決まる効果では、どちらも 0)。
    pub add: Fixed,
    pub mult: Fixed,
    /// M7c-2: 強さが式で決まるなら、`Modifier::strengths` の添字。
    pub strength: Option<u16>,
}

/// M7c-2: 式で決まる強さ 1 つ。
#[derive(Clone, Debug)]
pub struct StrengthExpr {
    /// 元の式 (表示用)。
    pub source: String,
    /// 乗算 (`mult`) か (偽なら加算 `add`)。
    pub mult: bool,
    /// 型付けした式 (変数を読んだ後に [`crate::stats::link`] が入れる)。
    pub(crate) expr: Option<Expr>,
}

/// M7c-2: 条件つきの修正値の条件。
#[derive(Clone, Debug)]
pub struct Condition {
    /// 元の式 (表示用)。
    pub source: String,
    pub(crate) expr: Option<Expr>,
}

/// 修正値 1 つ (検証済み)。
#[derive(Clone, Debug)]
pub struct Modifier {
    /// 修正値の id。M7d-2 の施設の効果では `building.<施設の id>` (修正値の id には `.` を使えないので重ならない)。
    pub id: String,
    /// 表示名のキー。
    pub name: String,
    /// M7c-2: 付ける先 (`Realm`・`State`・`Province`)。
    pub scope: ScopeKind,
    /// M7c-2: 条件 (あれば、付け外しなしで条件を満たす実体すべてに効く)。
    pub when: Option<Condition>,
    pub effects: Vec<ModifierEffect>,
    /// M7c-2: 式で決まる強さ (効果の順)。
    pub strengths: Vec<StrengthExpr>,
    /// M7d-2: 施設の効果なら、その施設の番号。強さはどれも 1 レベルあたり。
    pub(crate) building: Option<u16>,
}

impl Modifier {
    /// 条件と強さの式 (型付けした後だけ)。
    pub(crate) fn expressions(&self) -> impl Iterator<Item = &Expr> {
        let when = self.when.iter().filter_map(|w| w.expr.as_ref());
        when.chain(self.strengths.iter().filter_map(|s| s.expr.as_ref()))
    }

    /// `target` への強さの合計。式で決まる強さは `held` (評価して保持した値) から読む。`target` への効果が
    /// 無いか、式で決まる効果しか無いのにまだ評価していなければ `None`。
    ///
    /// `level` は施設のレベル (M7d-2。施設でなければ 1)。定数の強さに掛ける (`held` には掛けた後の値が入っている)。
    pub(crate) fn strength(
        &self,
        target: ModifierTarget,
        held: Option<&[Fixed]>,
        level: u32,
    ) -> Option<(Fixed, Fixed)> {
        let (mut add, mut mult, mut any) = (Fixed::ZERO, Fixed::ZERO, false);
        for e in self.effects.iter().filter(|e| e.target == target) {
            let Some(i) = e.strength else {
                add += e.add.mul_int(i64::from(level));
                mult += e.mult.mul_int(i64::from(level));
                any = true;
                continue;
            };
            let Some(&v) = held.and_then(|h| h.get(usize::from(i))) else {
                continue;
            };
            if self.strengths[usize::from(i)].mult {
                mult += v;
            } else {
                add += v;
            }
            any = true;
        }
        any.then_some((add, mult))
    }

    /// 日次に評価する式 (条件か強さ) を持つか。
    pub(crate) fn is_evaluated(&self) -> bool {
        self.when.is_some() || !self.strengths.is_empty()
    }
}

/// 既定の下限・上限 (下限 0・上限なし)。
const DEFAULT_BOUNDS: (Option<Fixed>, Option<Fixed>) = (Some(Fixed::ZERO), None);

/// 修正値の静的データ (`data/modifiers.json`)。
#[derive(Clone, Debug)]
pub struct Modifiers {
    /// ファイルがあったか。
    pub(crate) present: bool,
    /// `data_hash` に書く正規の並び (ファイルの内容を JSON にしたもの)。
    pub(crate) canonical: Vec<u8>,
    /// 修正値 (添字が修正値の番号)。先頭の `named` 個は `modifiers.json` の修正値 (id 昇順)、その後ろは
    /// M7d-2 の施設の効果 (施設の番号の順)。
    pub modifiers: Vec<Modifier>,
    /// `modifiers.json` で定義した修正値の数。
    pub(crate) named: usize,
    /// 州タグ → 修正値の番号 (書かれた順。予約名 `@temporary_capital` は含めない)。
    pub province_tags: BTreeMap<String, Vec<u16>>,
    /// M5a Step 4: 臨時首都に寄与する修正値の番号 (`province_tags` の `@temporary_capital`。昇順)。
    pub temporary_capital: Vec<u16>,
    /// 修正値の番号ごとの静的な出典 (州 ID 昇順、同じ州ならタグ名昇順)。
    pub(crate) static_sources: Vec<Vec<(ProvinceId, String)>>,
    /// 対象数値の種類ごとの下限・上限。
    pub(crate) bounds: [(Option<Fixed>, Option<Fixed>); 6],
    /// 対象数値の種類ごとに、その種類の効果を持つ修正値の番号 (昇順)。
    pub(crate) by_kind: [Vec<u16>; 6],
    /// M7c-2: 宣言された数値 (id 昇順。添字が [`StatId`])。
    pub stats: Vec<Stat>,
    /// M7c-2: 数値ごとに、その数値への効果を持つ修正値の番号 (昇順)。
    pub(crate) by_stat: Vec<Vec<u16>>,
    /// M7c-2: ステートか県の修正値が、県の産出 (`resource_income`) に効くか。
    pub(crate) place_income: bool,
    /// M7c-2: 県の修正値が、防御 (`unit_defense`) に効くか。
    pub(crate) place_defense: bool,
    /// M7c-2: 日次に評価する数値と修正値 (参照される側が先)。空なら評価しない。
    pub(crate) order: Vec<crate::stats::EvalNode>,
    /// M7c-2: 式の型付けまで終わったか (終わるまで式から数値は読めない)。
    pub(crate) linked: bool,
}

impl Default for Modifiers {
    fn default() -> Self {
        Self {
            present: false,
            canonical: Vec::new(),
            modifiers: Vec::new(),
            named: 0,
            province_tags: BTreeMap::new(),
            temporary_capital: Vec::new(),
            static_sources: Vec::new(),
            bounds: [DEFAULT_BOUNDS; 6],
            by_kind: Default::default(),
            stats: Vec::new(),
            by_stat: Vec::new(),
            place_income: false,
            place_defense: false,
            order: Vec::new(),
            linked: false,
        }
    }
}

impl Modifiers {
    /// `modifiers.json` があったか。
    pub fn is_present(&self) -> bool {
        self.present
    }

    /// `modifiers.json` で定義した修正値 (id 昇順。M7d-2 の施設の効果は含まない)。
    pub fn named(&self) -> &[Modifier] {
        &self.modifiers[..self.named]
    }

    /// id から修正値の番号を引く (id 昇順なので二分探索。M7d-2 の施設の効果は引けない)。
    pub fn index(&self, id: &str) -> Option<u16> {
        self.named()
            .binary_search_by(|m| m.id.as_str().cmp(id))
            .ok()
            .map(|i| i as u16)
    }

    /// id から番号を引く (M7d-2 の施設の効果 `building.<施設の id>` も引ける)。
    pub fn find(&self, id: &str) -> Option<u16> {
        let buildings = &self.modifiers[self.named..];
        self.index(id)
            .or_else(|| buildings.iter().position(|m| m.id == id).map(|i| self.building_index(i as u16)))
    }

    pub fn get(&self, index: u16) -> Option<&Modifier> {
        self.modifiers.get(usize::from(index))
    }

    /// M7d-2: 施設の効果の番号 (施設の番号から)。
    pub(crate) fn building_index(&self, building: u16) -> u16 {
        self.named as u16 + building
    }

    /// 末尾の修正値の効果を、対象数値ごとの索引に加える。
    fn index_last(&mut self) {
        let Some(m) = self.modifiers.last() else { return };
        let i = self.modifiers.len() as u16 - 1;
        for e in &m.effects {
            let list = match e.target.kind {
                ModifierKind::Stat(s) => &mut self.by_stat[usize::from(s.0)],
                k => &mut self.by_kind[k.builtin_index().unwrap_or_default()],
            };
            if list.last() != Some(&i) {
                list.push(i);
            }
            if m.scope != ScopeKind::Realm {
                self.place_income |= e.target.kind == ModifierKind::ResourceIncome;
                self.place_defense |= e.target.kind == ModifierKind::UnitDefense;
            }
        }
    }

    /// M7d-2: 施設 1 種の効果を、修正値として末尾に足す (施設の番号の順に呼ぶ)。
    pub(crate) fn push_building(&mut self, m: Modifier) {
        self.modifiers.push(m);
        self.static_sources.push(Vec::new());
        self.index_last();
    }

    /// 対象数値の種類の下限・上限。
    pub fn bounds(&self, kind: ModifierKind) -> (Option<Fixed>, Option<Fixed>) {
        match kind {
            ModifierKind::Stat(s) => self.stat(s).map_or((None, None), |s| (s.min, s.max)),
            _ => kind.builtin_index().map_or(DEFAULT_BOUNDS, |i| self.bounds[i]),
        }
    }

    /// その種類の効果を持つ修正値の番号 (昇順)。
    pub(crate) fn users(&self, kind: ModifierKind) -> &[u16] {
        match kind {
            ModifierKind::Stat(s) => self.by_stat.get(usize::from(s.0)).map_or(&[], Vec::as_slice),
            _ => kind.builtin_index().map_or(&[], |i| self.by_kind[i].as_slice()),
        }
    }

    /// その種類の効果を持つ修正値が 1 つでもあるか (無ければ基礎値のまま)。
    pub fn affects(&self, kind: ModifierKind) -> bool {
        !self.users(kind).is_empty()
    }

    /// M7c-2: 宣言された数値。
    pub fn stat(&self, id: StatId) -> Option<&Stat> {
        self.stats.get(usize::from(id.0))
    }

    /// M7c-2: id から宣言された数値を引く (id 昇順なので二分探索)。
    pub fn stat_index(&self, id: &str) -> Option<StatId> {
        self.stats
            .binary_search_by(|s| s.id.as_str().cmp(id))
            .ok()
            .map(|i| StatId(i as u16))
    }

    /// M7c-2: 県の産出に効くステート・県の修正値が定義されているか。
    pub fn has_place_income(&self) -> bool {
        self.place_income
    }

    /// M7c-2: ステート・県の修正値か、日次に評価する式があるか (動的状態に足すものがあるか)。
    pub(crate) fn has_place_state(&self) -> bool {
        !self.order.is_empty() || self.modifiers.iter().any(|m| m.scope != ScopeKind::Realm)
    }
}

/// 合成式 `clamp((base + add) × max(0, 1 + mult), min, max)`。
pub fn compose(base: Fixed, add: Fixed, mult: Fixed, min: Option<Fixed>, max: Option<Fixed>) -> Fixed {
    let factor = (Fixed::ONE + mult).max(Fixed::ZERO);
    let mut v = (base + add) * factor;
    if let Some(lo) = min {
        v = v.max(lo);
    }
    if let Some(hi) = max {
        v = v.min(hi);
    }
    v
}

/// 数値の id から番号を引く (`stats` は id 昇順)。
fn stat_index(stats: &[Stat], id: &str) -> Option<StatId> {
    stats.binary_search_by(|s| s.id.as_str().cmp(id)).ok().map(|i| StatId(i as u16))
}

/// 効果の列を検証する (修正値と、M7d-2 の施設で共通)。誤りは `errors` に積む。
pub(crate) fn compile_effects(
    world: &World,
    stats: &[Stat],
    at: &str,
    scope: ScopeKind,
    defs: &[ModifierEffectDef],
    errors: &mut Vec<String>,
) -> (Vec<ModifierEffect>, Vec<StrengthExpr>) {
    let mut effects = Vec::new();
    let mut strengths = Vec::new();
    for (i, e) in defs.iter().enumerate() {
        let at = format!("{at}.effects[{i}]");
        let kind = match e.target.strip_prefix(STAT_TARGET_PREFIX) {
            Some(id) => match stat_index(stats, id) {
                Some(s) => ModifierKind::Stat(s),
                None => {
                    errors.push(format!("{at}: 数値 `{id}` は stats にありません"));
                    continue;
                }
            },
            None => match ModifierKind::from_name(&e.target) {
                Some(k) => k,
                None => {
                    errors.push(format!(
                        "{at}: 未知の対象数値 `{}` です (unit_attack・unit_defense・unit_speed・resource_income・recruit_cost・reinforce_rate・stat.<id>)",
                        e.target
                    ));
                    continue;
                }
            },
        };
        let reachable = match kind {
            ModifierKind::Stat(s) => crate::stats::reaches(scope, stats[usize::from(s.0)].scope),
            ModifierKind::ResourceIncome => true,
            ModifierKind::UnitDefense => scope != ScopeKind::State,
            _ => scope == ScopeKind::Realm,
        };
        if !reachable {
            errors.push(format!(
                "{at}: `{}` には {} スコープの修正値は効きません (広いほうから狭いほうにだけ効きます。ステートと県に付けられる組み込みの数値は resource_income と、県の unit_defense だけです)",
                e.target,
                scope.name()
            ));
            continue;
        }
        let resource = match (&e.resource, kind.takes_resource()) {
            (None, _) => ResourceId::MAIN,
            (Some(r), true) => match world.catalog.resource_by_id(r) {
                Some(id) => id,
                None => {
                    errors.push(format!("{at}: 資源 `{r}` は resources.json にありません"));
                    continue;
                }
            },
            (Some(_), false) => {
                errors.push(format!(
                    "{at}: resource を書けるのは resource_income と recruit_cost だけです"
                ));
                continue;
            }
        };
        let (def, is_mult) = match (&e.add, &e.mult) {
            (Some(a), None) => (a, false),
            (None, Some(m)) => (m, true),
            _ => {
                errors.push(format!("{at}: add か mult のどちらか 1 つを書いてください"));
                continue;
            }
        };
        let (value, strength) = match def {
            StrengthDef::Value(v) => (*v, None),
            StrengthDef::Expr(source) => {
                strengths.push(StrengthExpr {
                    source: source.clone(),
                    mult: is_mult,
                    expr: None,
                });
                (Fixed::ZERO, Some(strengths.len() as u16 - 1))
            }
        };
        effects.push(ModifierEffect {
            target: ModifierTarget::with_resource(kind, resource),
            add: if is_mult { Fixed::ZERO } else { value },
            mult: if is_mult { value } else { Fixed::ZERO },
            strength,
        });
    }
    (effects, strengths)
}

/// `modifiers.json` を検証して [`Modifiers`] にする (州のタグとカタログを読んだ後に呼ぶ)。
/// 誤りはまとめて返す。
pub(crate) fn compile(world: &World, file: &ModifiersFile) -> Result<Modifiers, Vec<String>> {
    let mut errors = Vec::new();
    if file.modifiers.len() > MAX_MODIFIERS {
        return Err(vec![format!("修正値は {MAX_MODIFIERS} 個までです")]);
    }
    let stats = crate::stats::compile(&file.stats, &mut errors);
    let mut seen = std::collections::BTreeSet::new();
    let mut modifiers = Vec::new();
    for def in &file.modifiers {
        let at = format!("modifier `{}`", def.id);
        if !is_valid_id(&def.id) {
            errors.push(format!(
                "{at}: id は英小文字で始まり英小文字・数字・_ だけの 32 文字以内にしてください"
            ));
        }
        if !seen.insert(def.id.clone()) {
            errors.push(format!("{at}: id が重複しています"));
        }
        if def.effects.is_empty() || def.effects.len() > MAX_MODIFIER_EFFECTS {
            errors.push(format!(
                "{at}: effects は 1 個以上 {MAX_MODIFIER_EFFECTS} 個以下です"
            ));
        }
        if !matches!(def.scope, ScopeKind::Realm | ScopeKind::State | ScopeKind::Province) {
            errors.push(format!("{at}: scope は realm・state・province のどれかです"));
        }
        let (effects, strengths) = compile_effects(world, &stats, &at, def.scope, &def.effects, &mut errors);
        modifiers.push(Modifier {
            id: def.id.clone(),
            name: def
                .name
                .clone()
                .unwrap_or_else(|| format!("modifier.{}", def.id)),
            scope: def.scope,
            when: def.when.clone().map(|source| Condition { source, expr: None }),
            effects,
            strengths,
            building: None,
        });
    }
    modifiers.sort_by(|a, b| a.id.cmp(&b.id));
    let index = |id: &str| {
        modifiers
            .binary_search_by(|m| m.id.as_str().cmp(id))
            .ok()
            .map(|i| i as u16)
    };

    let mut province_tags = BTreeMap::new();
    let mut temporary_capital = Vec::new();
    for (tag, ids) in &file.province_tags {
        let at = format!("province_tags.{tag}");
        let reserved = tag == crate::capitals::TEMPORARY_CAPITAL_KEY;
        if reserved {
            if world.scenario.rules.capital_tag.is_none() {
                errors.push(format!(
                    "{at}: 臨時首都の修正値には scenario.json の rules.capital_tag が必要です"
                ));
            }
        } else if tag.starts_with('@') {
            errors.push(format!(
                "{at}: 未知の予約名です (使えるのは {})",
                crate::capitals::TEMPORARY_CAPITAL_KEY
            ));
        } else if !world.tag_names.iter().any(|t| t == tag) {
            errors.push(format!(
                "{at}: タグ `{tag}` を持つ州が provinces.json にありません"
            ));
        }
        let mut list = Vec::new();
        for id in ids {
            match index(id) {
                Some(m) if list.contains(&m) => {
                    errors.push(format!("{at}: 修正値 `{id}` が重複しています"))
                }
                Some(m) => {
                    let md: &Modifier = &modifiers[usize::from(m)];
                    if md.when.is_some() {
                        errors.push(format!(
                            "{at}: 修正値 `{id}` は when を持つので、タグでは付けられません (条件を満たす所すべてに効きます)"
                        ));
                    } else if md.scope == ScopeKind::State
                        || (reserved && md.scope != ScopeKind::Realm)
                    {
                        errors.push(format!(
                            "{at}: 修正値 `{id}` は {} スコープなので、ここには書けません",
                            md.scope.name()
                        ));
                    }
                    list.push(m)
                }
                None => errors.push(format!("{at}: 修正値 `{id}` は modifiers にありません")),
            }
        }
        if reserved {
            list.sort_unstable();
            temporary_capital = list;
        } else {
            province_tags.insert(tag.clone(), list);
        }
    }

    let mut bounds = [DEFAULT_BOUNDS; 6];
    for (name, b) in &file.bounds {
        let Some((kind, i)) =
            ModifierKind::from_name(name).and_then(|k| Some((k, k.builtin_index()?)))
        else {
            errors.push(format!(
                "bounds: 未知の対象数値 `{name}` です (stats の数値の下限と上限は stats に書きます)"
            ));
            continue;
        };
        debug_assert_eq!(kind.name(), name);
        if let (Some(lo), Some(hi)) = (b.min, b.max) {
            if lo > hi {
                errors.push(format!("bounds.{name}: min {lo} が max {hi} より大きいです"));
            }
        }
        bounds[i] = (b.min.or(DEFAULT_BOUNDS.0), b.max);
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // 静的な出典: 州 ID 昇順に、州のタグ (名前昇順) ごとの修正値。
    let mut static_sources: Vec<Vec<(ProvinceId, String)>> = vec![Vec::new(); modifiers.len()];
    for (p, tags) in world.province_tags.iter().enumerate() {
        for &t in tags {
            let name = &world.tag_names[usize::from(t)];
            for &m in province_tags.get(name).into_iter().flatten() {
                static_sources[usize::from(m)].push((ProvinceId(p as u16), name.clone()));
            }
        }
    }
    let mut out = Modifiers {
        present: true,
        canonical: serde_json::to_vec(file).unwrap_or_default(),
        modifiers: Vec::with_capacity(modifiers.len()),
        named: modifiers.len(),
        province_tags,
        temporary_capital,
        static_sources,
        bounds,
        by_stat: vec![Vec::new(); stats.len()],
        stats,
        ..Modifiers::default()
    };
    for m in modifiers {
        out.modifiers.push(m);
        out.index_last();
    }
    Ok(out)
}

// ---- 動的な状態と内訳 ----

/// 動的に付いている修正値 1 つ (`(陣営, 修正値の番号)` に対する値)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveModifier {
    /// 外れる日 (`GameClock::day_index`。この日の日次処理で外れる)。`None` = 無期限。
    pub until_day: Option<u64>,
    /// 付けた効果の出どころ (`on_province_controller_changed`、`decision <id>` など)。
    pub source: String,
}

impl ActiveModifier {
    /// `state_hash` 用の正規の並び。
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        match self.until_day {
            Some(d) => {
                out.push(1);
                out.extend_from_slice(&d.to_le_bytes());
            }
            None => out.push(0),
        }
        out.extend_from_slice(&(self.source.len() as u64).to_le_bytes());
        out.extend_from_slice(self.source.as_bytes());
    }
}

/// 内訳の 1 行の出典。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ModifierSource {
    /// 効果 `add_modifier` で付いた修正値 (`origin` は付けた効果の出どころ)。
    Active { origin: String },
    /// 支配している州のタグ。
    ProvinceTag { province: ProvinceId, tag: String },
    /// M5a Step 4: 臨時首都 (`province_tags` の `@temporary_capital`。`province` はいまの臨時首都)。
    TemporaryCapital { province: ProvinceId },
    /// M7c-2: 条件 (`when`) を満たしている。
    Condition,
    /// M7c-2: 県・ステートの修正値による、県の産出の増減の合計 (陣営の `resource_income` の内訳だけ)。
    Places { provinces: u32 },
    /// M7d-2: 施設 (`level` は今のレベル。強さは全レベルの合計)。
    Building { level: u32 },
}

/// 内訳の 1 行 (修正値 1 つの 1 つの出典)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModifierContribution {
    /// M7c-2: 修正値が付いている先のスコープ (陣営なら書かない)。
    #[serde(skip_serializing_if = "is_realm_scope")]
    pub scope: ScopeKind,
    pub modifier: String,
    /// 表示名のキー。
    pub name: String,
    pub source: ModifierSource,
    pub add: Fixed,
    pub mult: Fixed,
    /// 残り日数 (期限つきの動的な修正値だけ)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_days: Option<u64>,
}

/// [`World::modifier_breakdown`] の結果。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModifierBreakdown {
    pub target: ModifierTarget,
    pub base: Fixed,
    /// 出典の順 (修正値の id 昇順、動的 → 州 ID 昇順)。
    pub contributions: Vec<ModifierContribution>,
    pub total_add: Fixed,
    pub total_mult: Fixed,
    pub min: Option<Fixed>,
    pub max: Option<Fixed>,
    /// 合成した値 (寄与が無ければ `base`)。
    pub value: Fixed,
}

/// 寄与の出典 (借用)。
pub(crate) enum SourceRef<'a> {
    Active(&'a ActiveModifier),
    TemporaryCapital(ProvinceId),
    Province(ProvinceId, &'a str),
    Condition,
    Building(u32),
}

/// 寄与 1 つ ([`World::visit_contributions`])。
pub(crate) struct ContributionRef<'a> {
    pub modifier: u16,
    pub source: SourceRef<'a>,
    pub scope: ScopeKind,
    pub add: Fixed,
    pub mult: Fixed,
}

/// 内訳を作っている途中の合計。
#[derive(Default)]
struct BreakdownRows {
    rows: Vec<ModifierContribution>,
    add: Fixed,
    mult: Fixed,
}

impl World {
    /// 修正値の静的データ (`modifiers.json`)。
    pub fn modifiers(&self) -> &crate::modifiers::Modifiers {
        &self.modifiers
    }

    /// 動的に付いている修正値 (`(陣営, 修正値の番号)` 昇順)。
    pub fn active_modifiers(&self) -> &BTreeMap<(RealmId, u16), ActiveModifier> {
        &self.active_modifiers
    }

    /// `realm` に動的に付いている修正値 (id 昇順)。
    pub fn realm_active_modifiers(&self, realm: RealmId) -> Vec<(&Modifier, &ActiveModifier)> {
        self.active_modifiers
            .range((realm, 0)..=(realm, u16::MAX))
            .filter_map(|(&(_, m), a)| self.modifiers.get(m).map(|md| (md, a)))
            .collect()
    }

    /// `realm` に修正値 `id` が動的に付いているか。
    pub fn has_active_modifier(&self, realm: RealmId, id: &str) -> bool {
        self.modifiers
            .index(id)
            .is_some_and(|m| self.active_modifiers.contains_key(&(realm, m)))
    }

    /// 州タグの名前 (UTF-8 バイト順。全州のタグの和集合)。
    pub fn tag_names(&self) -> &[String] {
        &self.tag_names
    }

    /// 州のタグ (名前昇順)。
    pub fn province_tags(&self, province: ProvinceId) -> impl Iterator<Item = &str> + '_ {
        self.province_tags
            .get(usize::from(province.0))
            .into_iter()
            .flatten()
            .map(|&t| self.tag_names[usize::from(t)].as_str())
    }

    /// 州がタグ `tag` を持つか。
    pub fn province_has_tag(&self, province: ProvinceId, tag: &str) -> bool {
        self.province_tags(province).any(|t| t == tag)
    }

    /// 陣営の修正値のうち、`realm` への `target` の寄与を出典の順に訪ねる (モジュール説明の順)。
    pub(crate) fn visit_contributions<'a>(
        &'a self,
        realm: RealmId,
        target: ModifierTarget,
        f: &mut dyn FnMut(ContributionRef<'a>),
    ) {
        let mods = &*self.modifiers;
        if !mods.present || realm.0 == 0 {
            return;
        }
        for &m in mods.users(target.kind) {
            let md = &mods.modifiers[usize::from(m)];
            if md.scope != ScopeKind::Realm {
                continue;
            }
            let held = self.held.strengths(m, ScopeKey::Realm(realm));
            if md.when.is_some() && held.is_none() {
                continue; // 条件を満たしていない。
            }
            let Some((add, mult)) = md.strength(target, held, 1) else {
                continue;
            };
            let mut f = |source| {
                f(ContributionRef {
                    modifier: m,
                    source,
                    scope: ScopeKind::Realm,
                    add,
                    mult,
                })
            };
            if md.when.is_some() {
                f(SourceRef::Condition);
                continue;
            }
            if let Some(a) = self.active_modifiers.get(&(realm, m)) {
                f(SourceRef::Active(a));
            }
            if !mods.temporary_capital.is_empty() && mods.temporary_capital.binary_search(&m).is_ok() {
                if let Some(&p) = self.temporary_capitals.get(&realm) {
                    f(SourceRef::TemporaryCapital(p));
                }
            }
            for (p, tag) in &mods.static_sources[usize::from(m)] {
                if self
                    .provinces
                    .get(usize::from(p.0))
                    .is_some_and(|prov| prov.controller == Some(realm))
                {
                    f(SourceRef::Province(*p, tag));
                }
            }
        }
    }

    /// `realm` の `target` の値 (基礎値 `base` に修正値を合成する。寄与が無ければ `base`)。
    pub fn modified_value(&self, realm: RealmId, target: ModifierTarget, base: Fixed) -> Fixed {
        self.modified_value_in(realm, None, target, base, Fixed::ZERO)
    }

    /// [`World::modified_value`] に、県 `place` に付いた修正値と、加算 `extra` (0 なら無し) も合わせた値。
    pub(crate) fn modified_value_in(
        &self,
        realm: RealmId,
        place: Option<ProvinceId>,
        target: ModifierTarget,
        base: Fixed,
        extra: Fixed,
    ) -> Fixed {
        if !self.modifiers.affects(target.kind) {
            return base;
        }
        let (mut add, mut mult) = (extra, Fixed::ZERO);
        let mut n = u32::from(extra != Fixed::ZERO);
        let mut sum = |c: ContributionRef<'_>| {
            add += c.add;
            mult += c.mult;
            n += 1;
        };
        self.visit_contributions(realm, target, &mut sum);
        if let Some(p) = place {
            self.visit_place(ScopeKey::Province(p), target, &mut sum);
        }
        if n == 0 {
            return base;
        }
        let (lo, hi) = self.modifiers.bounds(target.kind);
        compose(base, add, mult, lo, hi)
    }

    /// Realm 単位の基礎値 (内訳の表示用。部隊の値は先頭の部隊の種類、収入はその資源の 1 日の収入)。
    pub fn modifier_base(&self, realm: RealmId, target: ModifierTarget) -> Fixed {
        let first = self.catalog.unit_type(UnitTypeId(0));
        match target.kind {
            ModifierKind::UnitAttack => first.attack,
            ModifierKind::UnitDefense => first.defense,
            ModifierKind::UnitSpeed => first.speed,
            ModifierKind::ResourceIncome => self.base_daily_income_of(realm, target.resource),
            ModifierKind::RecruitCost => first
                .recruit_cost
                .get(usize::from(target.resource.0))
                .copied()
                .unwrap_or(Fixed::ZERO),
            ModifierKind::ReinforceRate => self.scenario.rules.recovery_per_day(),
            ModifierKind::Stat(s) => self.stat_base(s, ScopeKey::Realm(realm)),
        }
    }

    /// UI 用の内訳 (基礎値は [`World::modifier_base`])。
    pub fn modifier_breakdown(&self, realm: RealmId, target: ModifierTarget) -> ModifierBreakdown {
        match target.kind {
            ModifierKind::Stat(s) => self.stat_breakdown(s, ScopeKey::Realm(realm)),
            _ => self.modifier_breakdown_with_base(realm, target, self.modifier_base(realm, target)),
        }
    }

    /// 基礎値を指定した内訳 (部隊の種類ごとの値など)。`value` は [`World::modified_value`] と同じ。
    pub fn modifier_breakdown_with_base(
        &self,
        realm: RealmId,
        target: ModifierTarget,
        base: Fixed,
    ) -> ModifierBreakdown {
        let mut out = BreakdownRows::default();
        let mut extra = Fixed::ZERO;
        self.visit_contributions(realm, target, &mut |c| self.push_row(&mut out, c));
        // M7c-2: 県とステートの修正値は、県の産出を変えてから陣営の収入に入る。内訳では 1 行にまとめる。
        if target.kind == ModifierKind::ResourceIncome && self.modifiers.place_income {
            let (delta, provinces) = self.place_income_delta(realm, target.resource);
            if provinces > 0 {
                extra = delta;
                out.add += delta;
                out.rows.push(ModifierContribution {
                    scope: ScopeKind::Realm,
                    modifier: String::new(),
                    name: "modifier.source.places".to_string(),
                    source: ModifierSource::Places { provinces },
                    add: delta,
                    mult: Fixed::ZERO,
                    remaining_days: None,
                });
            }
        }
        let value = self.modified_value_in(realm, None, target, base, extra);
        self.finish_breakdown(target, base, out, value, self.modifiers.bounds(target.kind))
    }

    /// M7c-2: 県にいる `realm` の部隊の防御の内訳 (陣営の修正値と、県の修正値。基礎値は先頭の部隊の種類)。
    pub fn defense_breakdown_at(&self, realm: RealmId, province: ProvinceId) -> ModifierBreakdown {
        let target = ModifierTarget::new(ModifierKind::UnitDefense);
        let base = self.modifier_base(realm, target);
        let mut out = BreakdownRows::default();
        let mut push = |c: ContributionRef<'_>| self.push_row(&mut out, c);
        self.visit_contributions(realm, target, &mut push);
        self.visit_place(ScopeKey::Province(province), target, &mut push);
        let value = self.modified_value_in(realm, Some(province), target, base, Fixed::ZERO);
        self.finish_breakdown(target, base, out, value, self.modifiers.bounds(target.kind))
    }

    /// M7c-2: 県 1 つの産出の内訳 (基礎値は `province_daily_income` と `production` の和。県の修正値と、
    /// 県に配ったステートの修正値)。
    pub fn province_income_breakdown(&self, province: ProvinceId, resource: ResourceId) -> ModifierBreakdown {
        let target = ModifierTarget::with_resource(ModifierKind::ResourceIncome, resource);
        let base = self.base_province_yield(province, resource);
        let mut out = BreakdownRows::default();
        self.visit_province_income(province, target, &mut |c| self.push_row(&mut out, c));
        let value = self.province_income(province, resource).0;
        self.finish_breakdown(target, base, out, value, (Some(Fixed::ZERO), None))
    }

    /// M7c-2: 宣言された数値 `stat` の、実体 `key` での内訳。`value` は [`World::stat_value`] と同じ。
    /// 評価しない実体 (脱落した陣営など) では、値と同じく基礎値も 0 で、寄与は無い。
    pub fn stat_breakdown(&self, stat: StatId, key: ScopeKey) -> ModifierBreakdown {
        let kind = ModifierKind::Stat(stat);
        let target = ModifierTarget::new(kind);
        let mut out = BreakdownRows::default();
        if !self.is_evaluated_entity(key) {
            return self.finish_breakdown(target, Fixed::ZERO, out, Fixed::ZERO, (None, None));
        }
        self.visit_stat(stat, key, &mut |c| self.push_row(&mut out, c));
        let value = self.stat_value(stat, key).unwrap_or(Fixed::ZERO);
        self.finish_breakdown(target, self.stat_base(stat, key), out, value, self.modifiers.bounds(kind))
    }

    fn push_row(&self, out: &mut BreakdownRows, c: ContributionRef<'_>) {
        let today = self.clock.day_index();
        let md = &self.modifiers.modifiers[usize::from(c.modifier)];
        out.add += c.add;
        out.mult += c.mult;
        let (source, remaining_days) = match c.source {
            SourceRef::Active(a) => (
                ModifierSource::Active {
                    origin: a.source.clone(),
                },
                a.until_day.map(|d| d.saturating_sub(today)),
            ),
            SourceRef::TemporaryCapital(province) => {
                (ModifierSource::TemporaryCapital { province }, None)
            }
            SourceRef::Province(province, tag) => (
                ModifierSource::ProvinceTag {
                    province,
                    tag: tag.to_string(),
                },
                None,
            ),
            SourceRef::Condition => (ModifierSource::Condition, None),
            SourceRef::Building(level) => (ModifierSource::Building { level }, None),
        };
        out.rows.push(ModifierContribution {
            scope: c.scope,
            modifier: md.id.clone(),
            name: md.name.clone(),
            source,
            add: c.add,
            mult: c.mult,
            remaining_days,
        });
    }

    fn finish_breakdown(
        &self,
        target: ModifierTarget,
        base: Fixed,
        out: BreakdownRows,
        value: Fixed,
        (min, max): (Option<Fixed>, Option<Fixed>),
    ) -> ModifierBreakdown {
        ModifierBreakdown {
            target,
            base,
            contributions: out.rows,
            total_add: out.add,
            total_mult: out.mult,
            min,
            max,
            value,
        }
    }

    // ---- 部隊・経済の値 (結線用) ----

    /// 戦闘の計算を部隊の種類も修正値も無い単純な形にできるか (種類が 1 つで攻防 1、攻防の修正値が
    /// いまどの陣営にも効いていない)。
    ///
    /// M5a Step 3: 攻防の修正値が定義にあるだけでは単純な形をやめない。州タグの静的な寄与がある修正値は
    /// 常に効くものとみなし、動的なものは付いている間だけ効くとみなす。倍率がすべて 1 なら単純な形と
    /// 一般の形 (`地形 × 1 ÷ 1`、平均倍率 1) は同じ値になるので、結果は変わらず速さだけが変わる。
    pub(crate) fn combat_uniform(&self) -> bool {
        self.catalog.uniform_types() && !self.combat_modifiers_in_effect()
    }

    /// 攻撃・防御の修正値が、いまどこかの陣営に寄与しうるか ([`World::combat_uniform`])。
    fn combat_modifiers_in_effect(&self) -> bool {
        let mods = &*self.modifiers;
        [ModifierKind::UnitAttack, ModifierKind::UnitDefense]
            .into_iter()
            .flat_map(|k| mods.users(k).iter().copied())
            .any(|m| {
                mods.modifiers[usize::from(m)].building.is_some_and(|b| self.has_building_anywhere(b))
                    || !mods.static_sources[usize::from(m)].is_empty()
                    || self.held.in_effect_anywhere(m)
                    || self.place_modifiers.keys().any(|&(a, _)| a == m)
                    || self.active_modifiers.keys().any(|&(_, a)| a == m)
                    || (!self.temporary_capitals.is_empty()
                        && mods.temporary_capital.binary_search(&m).is_ok())
            })
    }

    /// 部隊の攻撃の倍率 (種類の `attack` に所有者の `unit_attack` を合成)。
    pub fn unit_attack_value(&self, unit: &Unit) -> Fixed {
        let base = self.catalog.unit_type(unit.unit_type).attack;
        self.modified_value(unit.owner, ModifierTarget::new(ModifierKind::UnitAttack), base)
    }

    /// 部隊の防御の倍率 (種類の `defense` に所有者の `unit_defense` を合成)。
    ///
    /// M7c-2: 県の `unit_defense` (要塞など) は、部隊が **いまいる県** のものを同じ合計に足す。防御側の部隊は
    /// 戦場にいるので、戦闘・攻撃の見通し・AI の必要兵力がすべて同じ値を使う。
    pub fn unit_defense_value(&self, unit: &Unit) -> Fixed {
        let base = self.catalog.unit_type(unit.unit_type).defense;
        let place = self.modifiers.place_defense.then_some(unit.location);
        self.modified_value_in(
            unit.owner,
            place,
            ModifierTarget::new(ModifierKind::UnitDefense),
            base,
            Fixed::ZERO,
        )
    }

    /// M7c-2: 県の修正値だけを合成した防御の倍率 (部隊の倍率 1。守る部隊がまだいない県の見積もり用)。
    pub(crate) fn place_defense_factor(&self, province: ProvinceId) -> Fixed {
        if !self.modifiers.place_defense {
            return Fixed::ONE;
        }
        self.modified_value_in(
            RealmId(0),
            Some(province),
            ModifierTarget::new(ModifierKind::UnitDefense),
            Fixed::ONE,
            Fixed::ZERO,
        )
    }

    /// 部隊の速さ (種類の `speed` に所有者の `unit_speed` を合成)。
    pub fn unit_speed_value(&self, unit: &Unit) -> Fixed {
        let base = self.catalog.unit_type(unit.unit_type).speed;
        self.modified_value(unit.owner, ModifierTarget::new(ModifierKind::UnitSpeed), base)
    }

    /// `realm` が部隊の種類 `unit_type` を編成する費用 (資源の添字ごと。`recruit_cost` を合成)。
    pub fn recruit_costs(&self, realm: RealmId, unit_type: UnitTypeId) -> Vec<Fixed> {
        let base = &self.catalog.unit_type(unit_type).recruit_cost;
        if !self.modifiers.affects(ModifierKind::RecruitCost) {
            return base.clone();
        }
        base.iter()
            .enumerate()
            .map(|(i, &c)| {
                let target =
                    ModifierTarget::with_resource(ModifierKind::RecruitCost, ResourceId(i as u16));
                self.modified_value(realm, target, c)
            })
            .collect()
    }

    /// 1 日の兵力の回復量 (`rules.recovery_per_day` に `reinforce_rate` を合成)。
    pub fn reinforce_rate(&self, realm: RealmId) -> Fixed {
        self.modified_value(
            realm,
            ModifierTarget::new(ModifierKind::ReinforceRate),
            self.scenario.rules.recovery_per_day(),
        )
    }

    // ---- 動的な付与 ----

    /// 修正値 `m` を `realm` に付ける (既にあれば期限と出典を上書き)。
    pub(crate) fn add_modifier(
        &mut self,
        realm: RealmId,
        m: u16,
        days: Option<u32>,
        source: &str,
        events: &mut Vec<WorldEvent>,
    ) -> Result<(), String> {
        if realm.0 == 0 || self.realm(realm).is_none() {
            return Err("修正値を付ける陣営がありません".into());
        }
        let id = self
            .modifiers
            .get(m)
            .map(|md| md.id.clone())
            .ok_or_else(|| "修正値がありません".to_string())?;
        let until_day = days.map(|d| self.clock.day_index() + u64::from(d));
        self.active_modifiers.insert(
            (realm, m),
            ActiveModifier {
                until_day,
                source: source.to_string(),
            },
        );
        events.push(WorldEvent::ModifierAdded {
            realm,
            modifier: id,
            until_day,
        });
        self.hold_strengths(m, ScopeKey::Realm(realm), events);
        Ok(())
    }

    /// M7c-2: ステートか県の修正値 `m` を `place` に付ける (既にあれば期限と出典を上書き)。
    pub(crate) fn add_place_modifier(
        &mut self,
        place: ModifierPlace,
        m: u16,
        days: Option<u32>,
        source: &str,
        events: &mut Vec<WorldEvent>,
    ) -> Result<(), String> {
        if !self.is_evaluated_entity(place.key()) {
            return Err("修正値を付けられるのは、ID 1 以上のステートと陸の県だけです".into());
        }
        let id = self
            .modifiers
            .get(m)
            .map(|md| md.id.clone())
            .ok_or_else(|| "修正値がありません".to_string())?;
        let until_day = days.map(|d| self.clock.day_index() + u64::from(d));
        self.place_modifiers.insert(
            (m, place.key()),
            ActiveModifier {
                until_day,
                source: source.to_string(),
            },
        );
        events.push(WorldEvent::PlaceModifierAdded {
            place,
            modifier: id,
            until_day,
        });
        self.hold_strengths(m, place.key(), events);
        Ok(())
    }

    /// M7c-2: ステートか県の修正値 `m` を `place` から外す (付いていなければ何もしない)。
    pub(crate) fn remove_place_modifier(
        &mut self,
        place: ModifierPlace,
        m: u16,
        expired: bool,
        events: &mut Vec<WorldEvent>,
    ) {
        if self.place_modifiers.remove(&(m, place.key())).is_some() {
            let id = self.modifiers.get(m).map(|md| md.id.clone()).unwrap_or_default();
            events.push(WorldEvent::PlaceModifierRemoved {
                place,
                modifier: id,
                expired,
            });
        }
    }

    /// 修正値 `m` を `realm` から外す (付いていなければ何もしない)。
    pub(crate) fn remove_modifier(&mut self, realm: RealmId, m: u16, events: &mut Vec<WorldEvent>) {
        self.detach_modifier(realm, m, false, events);
    }

    /// 日次処理の最初: 期限を迎えた修正値を外す (`(陣営, 修正値)` 昇順。M7c-2: 続けて、ステートと県のものを
    /// `(修正値, 実体)` 昇順)。
    pub(crate) fn expire_modifiers(&mut self, events: &mut Vec<WorldEvent>) {
        self.expire_realm_modifiers(events);
        if !self.place_modifiers.is_empty() {
            self.expire_place_modifiers(events);
        }
    }

    fn expire_realm_modifiers(&mut self, events: &mut Vec<WorldEvent>) {
        if self.active_modifiers.is_empty() {
            return;
        }
        let today = self.clock.day_index();
        let expired: Vec<(RealmId, u16)> = self
            .active_modifiers
            .iter()
            .filter(|(_, a)| a.until_day.is_some_and(|d| d <= today))
            .map(|(&k, _)| k)
            .collect();
        for (realm, m) in expired {
            self.detach_modifier(realm, m, true, events);
        }
    }

    fn detach_modifier(&mut self, realm: RealmId, m: u16, expired: bool, events: &mut Vec<WorldEvent>) {
        if self.active_modifiers.remove(&(realm, m)).is_none() {
            return;
        }
        let lost = self
            .modifier_strengths(m, ScopeKey::Realm(realm))
            .into_iter()
            .map(|(target, strength)| {
                let (add, mult) = strength.unwrap_or_default();
                (target, add, mult)
            })
            .collect();
        events.push(WorldEvent::ModifierRemoved {
            realm,
            modifier: self.modifiers.get(m).map(|md| md.id.clone()).unwrap_or_default(),
            expired,
            lost,
        });
    }

    /// `state_hash` に書く節 (`modifiers.json` があるときだけ呼ばれる)。
    pub(crate) fn modifiers_hash_bytes(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.active_modifiers.len() as u64).to_le_bytes());
        for (&(realm, m), a) in &self.active_modifiers {
            out.extend_from_slice(&realm.0.to_le_bytes());
            out.extend_from_slice(&m.to_le_bytes());
            a.encode(out);
        }
    }
}

#[cfg(test)]
#[path = "modifiers_tests.rs"]
mod tests;
