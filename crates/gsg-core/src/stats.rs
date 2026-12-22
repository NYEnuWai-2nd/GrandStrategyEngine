//! M7c-2: シナリオが宣言する数値・式で決まる修正値の強さ・条件つきの修正値・ステートと県の修正値・
//! 変数の毎日の自動変化。
//!
//! # データ (`data/modifiers.json`)
//! ```json
//! {
//!   "stats": [
//!     { "id": "construction_speed", "scope": "state", "side": "owner",
//!       "base": "1", "min": 0, "max": 3,
//!       "display": { "good": "up", "unit": "percent", "decimals": 0 } }
//!   ],
//!   "modifiers": [
//!     { "id": "war_exhausted", "when": "realm.war_weariness >= 20",
//!       "effects": [ { "target": "stat.construction_speed",
//!                      "mult": "-(realm.war_weariness - 10) / 100" } ] },
//!     { "id": "fortress", "scope": "province",
//!       "effects": [ { "target": "unit_defense", "mult": 0.3 } ] }
//!   ],
//!   "province_tags": { "fort": ["fortress"] }
//! }
//! ```
//!
//! # 宣言する数値 (`stats`)
//! 値は `clamp((基礎値 + Σadd) × max(0, 1 + Σmult), min, max)` (`min`・`max` は書いたときだけ)。式からは
//! `<スコープ>.stat.<id>` で読む。寄与するのは、広いほうから順に次の修正値 ([`reaches`])。
//!
//! | 数値の `scope` | 陣営の修正値 | ステートの修正値 | 県の修正値 |
//! | --- | --- | --- | --- |
//! | `realm` | その陣営 | - | - |
//! | `state` | `side` の国 | そのステート | - |
//! | `province` | `side` の国 | その県のステート | その県 |
//!
//! `side` は `owner` (所有国。既定) か `controller` (支配国。ステートは [`World::state_controller`])。
//!
//! 値を持つのは、脱落していない陣営・ID 1 以上のステート・陸の県だけ ([`World::is_evaluated_entity`])。
//! それ以外の実体では 0 を返す。
//!
//! # 日次の評価
//! 式 (基礎値・条件 `when`・強さ `add` / `mult`) は、日次処理の最初に 1 回だけ評価して [`HeldValues`] に保持し、
//! 次の日まで変えない。順序は「期限切れ → 変数の `daily` → ここの評価」。ロードの直後にも評価する。
//! 数値そのものは保持せず、保持した値と付いている修正値から読むたびに合成する (定数の修正値は、これまでどおり
//! 付いた瞬間に効く)。`add_modifier` で付けた修正値の強さは、その場で評価する。
//!
//! 数値・修正値・`formulas` の参照が循環したらロード時のエラー。循環がなければ、参照される側から評価する
//! ([`Modifiers::order`])。評価に失敗したら、条件は偽、強さと基礎値は 0 とみなし、数値か修正値 1 つにつき 1 日 1 回、
//! 最初の失敗だけを [`WorldEvent::ScriptEffectFailed`] と診断に残す。
//!
//! # 組み込みの数値に効くステートと県の修正値
//! - `resource_income` (ステート・県): 県の産出 (`province_daily_income` と `production`) を変えてから、支配国の
//!   収入に入る。ステートの加算は、陸の県の数で割って配る (端数は ID の小さい県から 1 raw ずつ)。県の産出は
//!   0 より小さくならない。
//! - `unit_defense` (県): その県にいる部隊すべてに効く ([`World::unit_defense_value`])。
//!
//! # 決定論
//! [`HeldValues`] と `World::place_modifiers` は `state_hash` と `WorldSave` (v11) の対象。日中に決定やイベントが
//! 変数を変えるので、読み込んだ後に計算し直した値は元と違いうるため。ステートと県の修正値も評価する式も無い
//! シナリオでは、どちらも書かない。

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};

use crate::catalog::{is_valid_id, ResourceId};
use crate::fixed::Fixed;
use crate::modifiers::{
    compose, ActiveModifier, ContributionRef, Modifier, ModifierKind, ModifierTarget, Modifiers, SourceRef,
};
use crate::script::{
    evaluate_with_counts, Bindings, Compiler, Expr, RealmCounts, ScopeKey, ScopeKind, StaticRef,
    Value, ValueType,
};
use crate::types::{ModifierPlace, ProvinceId, ProvinceKind, RealmId, StateId, WorldEvent};
use crate::world::World;

/// 修正値の `target` で、宣言した数値を指す接頭辞 (`stat.<id>`)。
pub const STAT_TARGET_PREFIX: &str = "stat.";
/// 数値の数の上限。
pub const MAX_STATS: usize = 1024;
/// `display.decimals` の上限 (`Fixed` の桁数)。
pub const MAX_STAT_DECIMALS: u8 = 3;

/// 宣言された数値の番号 ([`Modifiers::stats`](crate::modifiers::Modifiers::stats) の添字。id 昇順)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StatId(pub u16);

// ---- ファイルの形 ----

/// 強さ・基礎値の書き方: 数か式。数として読める文字列 (`"0.5"`) は数とみなす。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StrengthDef {
    Value(Fixed),
    Expr(String),
}

impl Serialize for StrengthDef {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            StrengthDef::Value(v) => v.serialize(s),
            StrengthDef::Expr(e) => s.serialize_str(e),
        }
    }
}

impl<'de> Deserialize<'de> for StrengthDef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        if let serde_json::Value::String(s) = &v {
            return Ok(match s.parse::<Fixed>() {
                Ok(f) => StrengthDef::Value(f),
                Err(_) => StrengthDef::Expr(s.clone()),
            });
        }
        serde_json::from_value(v).map(StrengthDef::Value).map_err(de::Error::custom)
    }
}

/// ステートと県の数値に、どの国の修正値を足すか。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatSide {
    /// 所有国。
    #[default]
    Owner,
    /// 支配国。
    Controller,
}

/// 増えると有利か (画面の色分け)。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatGood {
    #[default]
    Up,
    Down,
    None,
}

/// 数値の単位 (画面の書式)。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatUnit {
    #[default]
    Number,
    /// 100 倍して `%` を付ける。
    Percent,
    /// 1 日あたりの量。
    PerDay,
}

/// 数値の見せ方 (`display`)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatDisplay {
    #[serde(default)]
    pub good: StatGood,
    #[serde(default)]
    pub unit: StatUnit,
    /// 小数の桁数 (0〜[`MAX_STAT_DECIMALS`])。
    #[serde(default = "default_decimals")]
    pub decimals: u8,
}

fn default_decimals() -> u8 {
    1
}

impl Default for StatDisplay {
    fn default() -> Self {
        Self {
            good: StatGood::Up,
            unit: StatUnit::Number,
            decimals: default_decimals(),
        }
    }
}

/// `stats` の 1 要素。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatDef {
    pub id: String,
    pub scope: ScopeKind,
    /// ステートと県だけ (省略時は `owner`)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<StatSide>,
    pub base: StrengthDef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<Fixed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<Fixed>,
    /// 表示名のキー (省略時は `stat.<id>`)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 画面での見せ方 (省略した数値は、開発者モードだけに出す)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<StatDisplay>,
}

// ---- 検証済みの形 ----

/// 宣言された数値 1 つ (検証済み)。
#[derive(Clone, Debug)]
pub struct Stat {
    pub id: String,
    /// 表示名のキー。
    pub name: String,
    pub scope: ScopeKind,
    pub side: StatSide,
    /// 定数の基礎値 (式で決まる数値では 0)。
    pub base: Fixed,
    /// 基礎値の式 (定数なら `None`)。
    pub base_source: Option<String>,
    pub(crate) base_expr: Option<Expr>,
    pub min: Option<Fixed>,
    pub max: Option<Fixed>,
    pub display: Option<StatDisplay>,
}

/// 日次に評価するもの 1 つ。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum EvalNode {
    /// 数値の基礎値。
    Stat(u16),
    /// 修正値の条件と強さ。
    Modifier(u16),
}

/// 日次に評価して保持する値 (動的状態。評価する式が無いシナリオでは空)。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HeldValues {
    /// 修正値の番号ごとの、効いている実体 → 式で決まる強さ ([`Modifier::strengths`](crate::modifiers::Modifier::strengths) の順)。
    /// `when` を持つ修正値は、ここにある実体でだけ効く。
    pub modifiers: Vec<BTreeMap<ScopeKey, Box<[Fixed]>>>,
    /// 数値の番号ごとの基礎値 (実体の ID が添字。基礎値が定数の数値は空)。
    pub bases: Vec<Vec<Fixed>>,
}

impl HeldValues {
    /// 修正値 `m` の、実体 `key` での強さ (評価していないか、条件を満たしていなければ `None`)。
    pub(crate) fn strengths(&self, m: u16, key: ScopeKey) -> Option<&[Fixed]> {
        self.modifiers.get(usize::from(m))?.get(&key).map(AsRef::as_ref)
    }

    /// 修正値 `m` の値を 1 つでも保持しているか。
    pub(crate) fn in_effect_anywhere(&self, m: u16) -> bool {
        self.modifiers.get(usize::from(m)).is_some_and(|h| !h.is_empty())
    }
}

/// `from` の修正値が `to` の数値に効くか (広いほうから狭いほうにだけ効く)。
pub(crate) fn reaches(from: ScopeKind, to: ScopeKind) -> bool {
    let rank = |s| match s {
        ScopeKind::Realm => Some(0),
        ScopeKind::State => Some(1),
        ScopeKind::Province => Some(2),
        ScopeKind::Global | ScopeKind::Unit => None,
    };
    matches!((rank(from), rank(to)), (Some(a), Some(b)) if a <= b)
}

/// 修正値を数えるときの、強さ 0 の寄与の合計。
#[derive(Default)]
struct Sums {
    add: Fixed,
    mult: Fixed,
    any: bool,
}

impl Sums {
    fn push(&mut self, c: &ContributionRef<'_>) {
        self.add += c.add;
        self.mult += c.mult;
        self.any = true;
    }
}

// ---- ロード ----

/// `stats` を検証する (id 昇順にする。式の型付けは [`link`])。
pub(crate) fn compile(defs: &[StatDef], errors: &mut Vec<String>) -> Vec<Stat> {
    if defs.len() > MAX_STATS {
        errors.push(format!("stats は {MAX_STATS} 個までです"));
        return Vec::new();
    }
    let mut out: Vec<Stat> = Vec::with_capacity(defs.len());
    for def in defs {
        let at = format!("stat `{}`", def.id);
        if !is_valid_id(&def.id) {
            errors.push(format!(
                "{at}: id は英小文字で始まり英小文字・数字・_ だけの 32 文字以内にしてください"
            ));
        }
        if out.iter().any(|s| s.id == def.id) {
            errors.push(format!("{at}: id が重複しています"));
            continue;
        }
        if !matches!(def.scope, ScopeKind::Realm | ScopeKind::State | ScopeKind::Province) {
            errors.push(format!("{at}: scope は realm・state・province のどれかです"));
        }
        if def.scope == ScopeKind::Realm && def.side.is_some() {
            errors.push(format!("{at}: side を書けるのはステートと県の数値だけです"));
        }
        if let (Some(lo), Some(hi)) = (def.min, def.max) {
            if lo > hi {
                errors.push(format!("{at}: min {lo} が max {hi} より大きいです"));
            }
        }
        if def.display.is_some_and(|d| d.decimals > MAX_STAT_DECIMALS) {
            errors.push(format!("{at}: display.decimals は 0〜{MAX_STAT_DECIMALS} です"));
        }
        let (base, base_source) = match &def.base {
            StrengthDef::Value(v) => (*v, None),
            StrengthDef::Expr(e) => (Fixed::ZERO, Some(e.clone())),
        };
        out.push(Stat {
            id: def.id.clone(),
            name: def.name.clone().unwrap_or_else(|| format!("stat.{}", def.id)),
            scope: def.scope,
            side: def.side.unwrap_or_default(),
            base,
            base_source,
            base_expr: None,
            min: def.min,
            max: def.max,
            display: def.display,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// 数値と修正値 (M7d-2 の施設の効果も含む) の式を型付けし、循環を調べて評価の順序を決める (変数を読んだ後に呼ぶ)。
/// 誤りはまとめて返す。
pub(crate) fn link(world: &mut World) -> Result<(), Vec<String>> {
    let mut mods = Modifiers::clone(&world.modifiers);
    let mut errors = Vec::new();
    {
        let tag = |t: &str| world.realm_by_tag(t);
        let c = Compiler {
            script: &world.script,
            tag: &tag,
        };
        let mut compile = |at: String, src: &str, scope: ScopeKind, want: ValueType| {
            match c.compile_for_scope(src, scope) {
                Ok(e) if e.ty() == want => return Some(e),
                Ok(e) => errors.push(format!(
                    "{at}: {want} 型の式が要りますが、`{src}` は {} 型です",
                    e.ty()
                )),
                Err(e) => errors.push(format!("{at}: `{src}`: {e}")),
            }
            None
        };
        for s in &mut mods.stats {
            if let Some(src) = &s.base_source {
                s.base_expr = compile(format!("stat `{}`.base", s.id), src, s.scope, ValueType::Fixed);
            }
        }
        for m in &mut mods.modifiers {
            let label = match m.building {
                Some(b) => format!("building `{}`", world.buildings.buildings()[usize::from(b)].id),
                None => format!("modifier `{}`", m.id),
            };
            if let Some(w) = &mut m.when {
                w.expr = compile(format!("{label}.when"), &w.source, m.scope, ValueType::Bool);
            }
            for s in &mut m.strengths {
                let key = if s.mult { "mult" } else { "add" };
                s.expr = compile(format!("{label}.{key}"), &s.source, m.scope, ValueType::Fixed);
            }
        }
    }
    if errors.is_empty() {
        match evaluation_order(world, &mods) {
            Ok(order) => mods.order = order,
            Err(cycle) => errors.push(format!("数値と修正値の式が循環しています: {cycle}")),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    mods.linked = true;
    if !mods.order.is_empty() {
        world.held = HeldValues {
            modifiers: vec![BTreeMap::new(); mods.modifiers.len()],
            bases: vec![Vec::new(); mods.stats.len()],
        };
    }
    world.modifiers = Arc::new(mods);
    Ok(())
}

/// 参照される側が先になる評価の順序。循環があれば `a -> b -> a` の形で返す。
///
/// 節は `formulas`・数値・修正値。数値はそれに効く修正値を、修正値はその条件と強さの式が読むものを参照する。
fn evaluation_order(world: &World, mods: &Modifiers) -> Result<Vec<EvalNode>, String> {
    let formulas = &world.script.formulas;
    let (nf, ns) = (formulas.len(), mods.stats.len());
    let stat_node = |s: u16| nf + usize::from(s);
    let modifier_node = |m: u16| nf + ns + usize::from(m);
    let mut edges: Vec<Vec<usize>> = Vec::with_capacity(nf + ns + mods.modifiers.len());
    let refs_of = |exprs: &mut dyn Iterator<Item = &Expr>| -> Vec<usize> {
        let mut refs = Vec::new();
        exprs.for_each(|e| e.static_refs(&mut refs));
        refs.into_iter()
            .filter_map(|r| match r {
                StaticRef::Formula(i) => Some(i as usize),
                StaticRef::Stat(s) => Some(stat_node(s)),
                // 付け外しする修正値が付いているかどうかは、式では決まらない。
                StaticRef::Modifier(m) => mods.modifiers[usize::from(m)]
                    .when
                    .is_some()
                    .then(|| modifier_node(m)),
                // M7d-2: 施設のレベルは式からは決まらないが、レベルを通した循環も誤りとして扱う (決定)。
                StaticRef::Building(b) => Some(modifier_node(mods.building_index(b))),
                // 変数の値は、評価の前に決まっている。
                StaticRef::Var(_) => None,
            })
            .collect()
    };
    for f in formulas {
        edges.push(refs_of(&mut std::iter::once(&f.expr)));
    }
    for (i, s) in mods.stats.iter().enumerate() {
        let mut e = refs_of(&mut s.base_expr.iter());
        e.extend(mods.by_stat[i].iter().map(|&m| modifier_node(m)));
        edges.push(e);
    }
    for m in &mods.modifiers {
        let when = m.when.iter().filter_map(|w| w.expr.as_ref());
        edges.push(refs_of(&mut when.chain(m.strengths.iter().filter_map(|s| s.expr.as_ref()))));
    }
    let label = |i: usize| -> String {
        if i < nf {
            formulas[i].name.clone()
        } else if i < nf + ns {
            let s = &mods.stats[i - nf];
            format!("{}.stat.{}", s.scope.name(), s.id)
        } else {
            source_label(world, &mods.modifiers[i - nf - ns])
        }
    };
    // 深さ優先の帰りがけ順 (0 = 未訪問、1 = 途中、2 = 済み)。深い参照でもスタックを使い切らないように、
    // 再帰ではなく (節, 次に見る辺) の列で進める。
    let mut mark = vec![0u8; edges.len()];
    let mut order = Vec::new();
    for root in 0..edges.len() {
        if mark[root] != 0 {
            continue;
        }
        mark[root] = 1;
        let mut path = vec![(root, 0usize)];
        while let Some(&mut (i, ref mut next)) = path.last_mut() {
            if let Some(&j) = edges[i].get(*next) {
                *next += 1;
                match mark[j] {
                    0 => {
                        mark[j] = 1;
                        path.push((j, 0));
                    }
                    1 => {
                        let start = path.iter().position(|&(k, _)| k == j).unwrap_or(0);
                        let mut names: Vec<String> =
                            path[start..].iter().map(|&(k, _)| label(k)).collect();
                        names.push(label(j));
                        return Err(names.join(" -> "));
                    }
                    _ => {}
                }
                continue;
            }
            mark[i] = 2;
            path.pop();
            if i >= nf + ns {
                let m = i - nf - ns;
                if mods.modifiers[m].is_evaluated() {
                    order.push(EvalNode::Modifier(m as u16));
                }
            } else if i >= nf && mods.stats[i - nf].base_expr.is_some() {
                order.push(EvalNode::Stat((i - nf) as u16));
            }
        }
    }
    Ok(order)
}

/// 修正値の呼び名 (循環と失敗の出どころ)。
fn source_label(world: &World, m: &Modifier) -> String {
    match m.building {
        Some(b) => format!("building {}", world.buildings.buildings()[usize::from(b)].id),
        None => format!("modifier {}", m.id),
    }
}

impl World {
    // ---- 読み取り ----

    /// ステートの支配国: 陸の県を最も多く支配する陣営 (直接の Realm)。同数なら所有国、それも違えば ID が最小の
    /// 陣営。支配されている陸の県が無ければ無所属 (`RealmId(0)`)。
    pub fn state_controller(&self, state: StateId) -> RealmId {
        let Some(st) = self.state(state) else {
            return RealmId(0);
        };
        let mut counts: BTreeMap<RealmId, u32> = BTreeMap::new();
        for &p in &st.provinces {
            let holder = self
                .province(p)
                .filter(|p| p.kind == ProvinceKind::Land)
                .and_then(|p| p.controller)
                .filter(|c| c.0 != 0);
            if let Some(c) = holder {
                *counts.entry(c).or_insert(0) += 1;
            }
        }
        counts
            .into_iter()
            .max_by_key(|&(r, n)| (n, r == st.owner, std::cmp::Reverse(r)))
            .map_or(RealmId(0), |(r, _)| r)
    }

    /// 数値と条件を評価する実体か: 脱落していない陣営 (傀儡は宗主が脱落していなければ)・ID 1 以上のステート・
    /// 陸の県。
    pub fn is_evaluated_entity(&self, key: ScopeKey) -> bool {
        match key {
            ScopeKey::Global => false,
            ScopeKey::Realm(r) => {
                r.0 != 0
                    && self.realm(r).is_some()
                    && !self.eliminated_realms.contains(&self.top_realm(r))
            }
            ScopeKey::State(s) => s.0 != 0 && self.state(s).is_some(),
            ScopeKey::Province(p) => {
                p.0 != 0 && self.province(p).is_some_and(|p| p.kind == ProvinceKind::Land)
            }
        }
    }

    /// 宣言された数値 `stat` の、実体 `key` での値 (修正値を合成した後)。評価しない実体と、スコープの違う実体では 0。
    /// ロードの途中 (式を型付けする前) は `None`。
    pub fn stat_value(&self, stat: StatId, key: ScopeKey) -> Option<Fixed> {
        if !self.modifiers.linked {
            return None;
        }
        let s = self.modifiers.stat(stat)?;
        if s.scope != key.kind() || !self.is_evaluated_entity(key) {
            return Some(Fixed::ZERO);
        }
        let mut sums = Sums::default();
        self.visit_stat(stat, key, &mut |c| sums.push(&c));
        Some(compose(self.stat_base(stat, key), sums.add, sums.mult, s.min, s.max))
    }

    /// 宣言された数値の基礎値 (式で決まるものは、最後に評価した値)。
    pub fn stat_base(&self, stat: StatId, key: ScopeKey) -> Fixed {
        let Some(s) = self.modifiers.stat(stat) else {
            return Fixed::ZERO;
        };
        if s.base_source.is_none() {
            return s.base;
        }
        let i = key.id().map_or(0, |i| i as usize);
        self.held
            .bases
            .get(usize::from(stat.0))
            .and_then(|b| b.get(i))
            .copied()
            .unwrap_or(Fixed::ZERO)
    }

    /// 修正値 `m` が実体 `key` に効いているか (`has_modifier`): `when` を持つものは条件を満たしているか、
    /// それ以外は付いているか。県のタグによる固定の寄与は含まない。
    pub(crate) fn modifier_in_effect(&self, m: u16, key: ScopeKey) -> bool {
        if self.modifiers.get(m).is_some_and(|md| md.when.is_some()) {
            return self.held.strengths(m, key).is_some();
        }
        match key {
            ScopeKey::Realm(r) => self.active_modifiers.contains_key(&(r, m)),
            _ => self.place_modifiers.contains_key(&(m, key)),
        }
    }

    /// 修正値 `m` の効果ごとの、実体 `key` での強さ `(add, mult)` (書いた順。式で決まる強さは、最後に評価した値。
    /// 評価していなければ `None`)。画面の表示用。施設の効果 (M7d-2) では、今のレベルでの合計。
    pub fn modifier_strengths(&self, m: u16, key: ScopeKey) -> Vec<(ModifierTarget, Option<(Fixed, Fixed)>)> {
        let Some(md) = self.modifiers.get(m) else {
            return Vec::new();
        };
        let held = self.held.strengths(m, key);
        let level = md.building.map_or(1, |b| i64::from(self.level_at(key, b)));
        md.effects
            .iter()
            .map(|e| {
                let value = match e.strength.map(usize::from) {
                    None => Some((e.add.mul_int(level), e.mult.mul_int(level))),
                    Some(i) => held.and_then(|h| h.get(i)).map(|&v| {
                        if md.strengths[i].mult {
                            (Fixed::ZERO, v)
                        } else {
                            (v, Fixed::ZERO)
                        }
                    }),
                };
                (e.target, value)
            })
            .collect()
    }

    /// ステートと県に付いている修正値 (`(修正値の番号, 実体)` 昇順)。
    pub fn place_modifiers(&self) -> &BTreeMap<(u16, ScopeKey), ActiveModifier> {
        &self.place_modifiers
    }

    /// 数値 `stat` の、陣営の修正値を取る国 (`side`)。
    pub fn stat_realm(&self, stat: StatId, key: ScopeKey) -> RealmId {
        let side = self.modifiers.stat(stat).map_or(StatSide::Owner, |s| s.side);
        match (key, side) {
            (ScopeKey::Global, _) => RealmId(0),
            (ScopeKey::Realm(r), _) => r,
            (ScopeKey::State(s), StatSide::Owner) => self.state_owner(s),
            (ScopeKey::State(s), StatSide::Controller) => self.state_controller(s),
            (ScopeKey::Province(p), StatSide::Owner) => self.province_owner(p),
            (ScopeKey::Province(p), StatSide::Controller) => {
                self.province(p).and_then(|p| p.controller).unwrap_or(RealmId(0))
            }
        }
    }

    /// 数値 `stat` への寄与を、陣営 → ステート → 県の順に訪ねる。
    pub(crate) fn visit_stat<'a>(&'a self, stat: StatId, key: ScopeKey, f: &mut dyn FnMut(ContributionRef<'a>)) {
        let Some(s) = self.modifiers.stat(stat) else {
            return;
        };
        let kind = ModifierKind::Stat(stat);
        if s.scope != key.kind() || !self.modifiers.affects(kind) {
            return;
        }
        let target = ModifierTarget::new(kind);
        self.visit_contributions(self.stat_realm(stat, key), target, f);
        if let ScopeKey::Province(p) = key {
            if let Some(st) = self.province(p).and_then(|p| p.state_id).filter(|s| s.0 != 0) {
                self.visit_place(ScopeKey::State(st), target, f);
            }
        }
        self.visit_place(key, target, f);
    }

    /// ステートか県 `key` そのものに付いている修正値の、`target` への寄与を修正値の id 順に訪ねる
    /// (`Realm`・`Global` では何もしない)。
    pub(crate) fn visit_place<'a>(
        &'a self,
        key: ScopeKey,
        target: ModifierTarget,
        f: &mut dyn FnMut(ContributionRef<'a>),
    ) {
        let scope = key.kind();
        if !matches!(scope, ScopeKind::State | ScopeKind::Province) {
            return;
        }
        let mods = &*self.modifiers;
        for &m in mods.users(target.kind) {
            let md = &mods.modifiers[usize::from(m)];
            if md.scope != scope {
                continue;
            }
            let held = self.held.strengths(m, key);
            if md.when.is_some() && held.is_none() {
                continue;
            }
            let level = md.building.map_or(1, |b| self.level_at(key, b));
            if level == 0 {
                continue; // 施設が建っていない (M7d-2)。
            }
            let Some((add, mult)) = md.strength(target, held, level) else {
                continue;
            };
            let mut f = |source| {
                f(ContributionRef {
                    modifier: m,
                    source,
                    scope,
                    add,
                    mult,
                })
            };
            if md.when.is_some() {
                f(SourceRef::Condition);
                continue;
            }
            if md.building.is_some() {
                f(SourceRef::Building(level));
                continue;
            }
            if let Some(a) = self.place_modifiers.get(&(m, key)) {
                f(SourceRef::Active(a));
            }
            if let ScopeKey::Province(p) = key {
                let list = &mods.static_sources[usize::from(m)];
                let start = list.partition_point(|&(q, _)| q < p);
                for (q, tag) in list[start..].iter().take_while(|&&(q, _)| q == p) {
                    f(SourceRef::Province(*q, tag));
                }
            }
        }
    }

    // ---- 県の産出 ----

    /// 県の産出の基礎値 (`province_daily_income` と、その県の `production`)。
    pub(crate) fn base_province_yield(&self, province: ProvinceId, resource: ResourceId) -> Fixed {
        let flat = self.catalog.resource(resource).map_or(Fixed::ZERO, |r| r.province_daily_income);
        let produced: Fixed = self
            .province_production
            .get(usize::from(province.0))
            .into_iter()
            .flatten()
            .filter(|&&(r, _)| r == resource)
            .map(|&(_, v)| v)
            .sum();
        flat + produced
    }

    /// 県の産出への、ステートと県の修正値の寄与を訪ねる。ステートの加算は、陸の県の数で割った分け前にする。
    pub(crate) fn visit_province_income<'a>(
        &'a self,
        province: ProvinceId,
        target: ModifierTarget,
        f: &mut dyn FnMut(ContributionRef<'a>),
    ) {
        if !self.modifiers.place_income || !self.is_evaluated_entity(ScopeKey::Province(province)) {
            return;
        }
        let state = self.province(province).and_then(|p| p.state_id).filter(|s| s.0 != 0);
        if let Some((sid, st)) = state.and_then(|s| Some((s, self.state(s)?))) {
            // (陸の県の数, そのうちこの県より ID の小さいものの数)。
            let mut share: Option<(i64, i64)> = None;
            self.visit_place(ScopeKey::State(sid), target, &mut |mut c| {
                if c.add != Fixed::ZERO {
                    let (n, k) = *share.get_or_insert_with(|| {
                        let land = |p: &&ProvinceId| {
                            self.province(**p).is_some_and(|p| p.kind == ProvinceKind::Land)
                        };
                        let n = st.provinces.iter().filter(land).count() as i64;
                        let k = st.provinces.iter().filter(land).filter(|&&p| p < province).count() as i64;
                        (n.max(1), k)
                    });
                    c.add = split_share(c.add, n, k);
                }
                f(c);
            });
        }
        self.visit_place(ScopeKey::Province(province), target, f);
    }

    /// 県の産出 (ステートと県の修正値を合成した値) と、修正値が 1 つでも効いたか。
    pub(crate) fn province_income(&self, province: ProvinceId, resource: ResourceId) -> (Fixed, bool) {
        let base = self.base_province_yield(province, resource);
        let target = ModifierTarget::with_resource(ModifierKind::ResourceIncome, resource);
        let mut sums = Sums::default();
        self.visit_province_income(province, target, &mut |c| sums.push(&c));
        if !sums.any {
            return (base, false);
        }
        (compose(base, sums.add, sums.mult, Some(Fixed::ZERO), None), true)
    }

    /// 県の産出の増減を支配国ごとに合計したもの (`index == RealmId.0`。`(増減, 効いた県の数)`)。
    /// ステートと県の `resource_income` が定義されていなければ空。
    pub(crate) fn place_income_deltas(&self, resource: ResourceId) -> Vec<(Fixed, u32)> {
        if !self.modifiers.place_income {
            return Vec::new();
        }
        let mut out = vec![(Fixed::ZERO, 0u32); self.realms.len()];
        for p in self.provinces.iter().skip(1) {
            if p.kind != ProvinceKind::Land {
                continue;
            }
            let Some(slot) = p.controller.filter(|c| c.0 != 0).and_then(|c| out.get_mut(usize::from(c.0)))
            else {
                continue;
            };
            let (value, any) = self.province_income(p.id, resource);
            if any {
                slot.0 += value - self.base_province_yield(p.id, resource);
                slot.1 += 1;
            }
        }
        out
    }

    /// `realm` の分の [`World::place_income_deltas`]。
    pub(crate) fn place_income_delta(&self, realm: RealmId, resource: ResourceId) -> (Fixed, u32) {
        self.place_income_deltas(resource)
            .get(usize::from(realm.0))
            .copied()
            .unwrap_or_default()
    }

    // ---- 日次処理 ----

    /// ステートと県の修正値のうち、期限を迎えたものを外す。
    pub(crate) fn expire_place_modifiers(&mut self, events: &mut Vec<WorldEvent>) {
        let today = self.clock.day_index();
        let expired: Vec<(u16, ModifierPlace)> = self
            .place_modifiers
            .iter()
            .filter(|(_, a)| a.until_day.is_some_and(|d| d <= today))
            .filter_map(|(&(m, key), _)| Some((m, ModifierPlace::from_key(key)?)))
            .collect();
        for (m, place) in expired {
            self.remove_place_modifier(place, m, true, events);
        }
    }

    /// 変数の毎日の自動変化 (`daily`)。すべての変化を評価してから書き込む。失敗した変数は、その実体だけ変えない。
    pub(crate) fn apply_daily_changes(&mut self, events: &mut Vec<WorldEvent>) {
        if self.script.daily.is_empty() {
            return;
        }
        let script = Arc::clone(&self.script);
        let counts = OnceCell::new();
        let mut changes = Vec::new();
        let mut failures = Vec::new();
        for d in &script.daily {
            let decl = &script.vars[d.var as usize];
            let mut failure = None;
            for key in self.entities(decl.scope) {
                let now = match self.variable_value(d.var, key) {
                    Some(Value::Fixed(v)) => v,
                    _ => continue,
                };
                match self.eval_held_fixed(&d.expr, key, &counts) {
                    Ok(v) => {
                        let mut next = now + v;
                        if let Some(lo) = decl.min {
                            next = next.max(lo);
                        }
                        if let Some(hi) = decl.max {
                            next = next.min(hi);
                        }
                        if next != now {
                            changes.push((d.var, key, next));
                        }
                    }
                    Err(e) => {
                        failure.get_or_insert((key, e));
                    }
                }
            }
            if let Some((key, e)) = failure {
                failures.push((key, format!("variable {} daily", decl.name), e));
            }
        }
        for (var, key, v) in changes {
            self.store_variable(var, key, Value::Fixed(v));
        }
        self.report_failures(failures, events);
    }

    /// 数値の基礎値・条件・強さを評価して保持する (依存の順。評価する式が無ければ何もしない)。
    pub(crate) fn evaluate_held(&mut self, events: &mut Vec<WorldEvent>) {
        if self.modifiers.order.is_empty() {
            return;
        }
        let mods = Arc::clone(&self.modifiers);
        // 評価の間は県の支配も部隊も変わらないので、Realm ごとの集計を使い回せる。
        let counts = OnceCell::new();
        let mut failures = Vec::new();
        for &node in &mods.order {
            let mut failure: Option<(ScopeKey, String)> = None;
            let source = match node {
                EvalNode::Stat(i) => {
                    let s = &mods.stats[usize::from(i)];
                    let Some(expr) = &s.base_expr else { continue };
                    let mut bases = vec![Fixed::ZERO; self.entity_count(s.scope)];
                    for key in self.entities(s.scope) {
                        match self.eval_held_fixed(expr, key, &counts) {
                            Ok(v) => bases[key.id().map_or(0, |i| i as usize)] = v,
                            Err(e) => {
                                failure.get_or_insert((key, e));
                            }
                        }
                    }
                    self.held.bases[usize::from(i)] = bases;
                    format!("stat {} base", s.id)
                }
                EvalNode::Modifier(m) => {
                    let md = &mods.modifiers[usize::from(m)];
                    let mut held = BTreeMap::new();
                    let holders = match &md.when {
                        Some(w) => {
                            let Some(expr) = &w.expr else { continue };
                            let mut keys = Vec::new();
                            for key in self.entities(md.scope) {
                                let v = evaluate_with_counts(self, expr, Bindings::for_key(key), &counts);
                                match v {
                                    Ok(Value::Bool(true)) => keys.push(key),
                                    Ok(_) => {}
                                    Err(e) => {
                                        failure.get_or_insert((key, e.to_string()));
                                    }
                                }
                            }
                            keys
                        }
                        None => self.modifier_holders(&mods, m),
                    };
                    for key in holders {
                        let (values, e) = self.eval_strengths(&mods, m, key, &counts);
                        if let Some(e) = e {
                            failure.get_or_insert((key, e));
                        }
                        held.insert(key, values);
                    }
                    self.held.modifiers[usize::from(m)] = held;
                    source_label(self, md)
                }
            };
            if let Some((key, e)) = failure {
                failures.push((key, source, e));
            }
        }
        self.report_failures(failures, events);
    }

    /// 日の途中で付けた修正値の強さを、その場で評価して保持する (式で決まる強さが無ければ何もしない)。
    pub(crate) fn hold_strengths(&mut self, m: u16, key: ScopeKey, events: &mut Vec<WorldEvent>) {
        let mods = Arc::clone(&self.modifiers);
        let md = &mods.modifiers[usize::from(m)];
        if md.strengths.is_empty() || !self.is_evaluated_entity(key) {
            return;
        }
        let (values, e) = self.eval_strengths(&mods, m, key, &OnceCell::new());
        self.held.modifiers[usize::from(m)].insert(key, values);
        if let Some(e) = e {
            self.report_failures(vec![(key, format!("modifier {}", md.id), e)], events);
        }
    }

    /// 強さの式を評価する。失敗した式は 0 とみなし、最初の失敗の理由も返す。施設の効果 (M7d-2) では、今のレベルを
    /// 掛けた値にする (その日の後でレベルが変わっても、次の日の評価まで変えない)。
    fn eval_strengths(
        &self,
        mods: &Modifiers,
        m: u16,
        key: ScopeKey,
        counts: &OnceCell<RealmCounts>,
    ) -> (Box<[Fixed]>, Option<String>) {
        let mut failure = None;
        let md = &mods.modifiers[usize::from(m)];
        let level = md.building.map_or(1, |b| i64::from(self.level_at(key, b)));
        let values = md
            .strengths
            .iter()
            .map(|s| {
                let Some(expr) = &s.expr else { return Fixed::ZERO };
                let v = self.eval_held_fixed(expr, key, counts).unwrap_or_else(|e| {
                    failure.get_or_insert(e);
                    Fixed::ZERO
                });
                v.mul_int(level)
            })
            .collect();
        (values, failure)
    }

    fn eval_held_fixed(
        &self,
        expr: &Expr,
        key: ScopeKey,
        counts: &OnceCell<RealmCounts>,
    ) -> Result<Fixed, String> {
        match evaluate_with_counts(self, expr, Bindings::for_key(key), counts) {
            Ok(Value::Fixed(v)) => Ok(v),
            Ok(v) => Err(format!("fixed 以外の値 {}", self.format_value(v))),
            Err(e) => Err(e.to_string()),
        }
    }

    /// `when` を持たない修正値 `m` が付いている実体 (評価する実体だけ。昇順・重複なし)。
    fn modifier_holders(&self, mods: &Modifiers, m: u16) -> Vec<ScopeKey> {
        let md = &mods.modifiers[usize::from(m)];
        if let Some(b) = md.building {
            return self.building_holders(b).collect();
        }
        let tagged = mods.static_sources[usize::from(m)].iter();
        let mut keys: Vec<ScopeKey> = match md.scope {
            ScopeKind::Realm => {
                let attached = self.active_modifiers.keys().filter(|&&(_, a)| a == m).map(|&(r, _)| r);
                let by_tag = tagged.filter_map(|&(p, _)| self.province(p)?.controller);
                let temporary = self
                    .temporary_capitals
                    .keys()
                    .copied()
                    .filter(|_| mods.temporary_capital.binary_search(&m).is_ok());
                attached.chain(by_tag).chain(temporary).map(ScopeKey::Realm).collect()
            }
            _ => self
                .place_modifiers
                .range((m, ScopeKey::Global)..)
                .take_while(|((a, _), _)| *a == m)
                .map(|(&(_, key), _)| key)
                .chain(tagged.map(|&(p, _)| ScopeKey::Province(p)))
                .collect(),
        };
        keys.sort_unstable();
        keys.dedup();
        keys.retain(|&k| self.is_evaluated_entity(k));
        keys
    }

    /// `scope` の実体の数 (ID 0 を含む。保持する列の長さ)。
    pub(crate) fn entity_count(&self, scope: ScopeKind) -> usize {
        match scope {
            ScopeKind::Realm => self.realms.len(),
            ScopeKind::State => self.states.len(),
            ScopeKind::Province => self.provinces.len(),
            ScopeKind::Global | ScopeKind::Unit => 0,
        }
    }

    /// 評価する実体 (ID 昇順。`Global` は 1 つ)。
    fn entities(&self, scope: ScopeKind) -> Vec<ScopeKey> {
        if scope == ScopeKind::Global {
            return vec![ScopeKey::Global];
        }
        (1..self.entity_count(scope).max(1) as u16)
            .filter_map(|i| ScopeKey::of(scope, i))
            .filter(|&k| self.is_evaluated_entity(k))
            .collect()
    }

    /// 失敗を知らせる (`source` 1 つにつき 1 日 1 件。同じ日の 2 件目からは捨てる)。
    fn report_failures(&mut self, failures: Vec<(ScopeKey, String, String)>, events: &mut Vec<WorldEvent>) {
        let today = self.clock.day_index();
        for (key, source, reason) in failures {
            if !self.diagnostics.first_today(&source, today) {
                continue;
            }
            let realm = match key {
                ScopeKey::Global => RealmId(0),
                ScopeKey::Realm(r) => r,
                ScopeKey::State(s) => self.state_owner(s),
                ScopeKey::Province(p) => self.province_owner(p),
            };
            let place = match key {
                ScopeKey::State(s) => format!(" (state {})", s.0),
                ScopeKey::Province(p) => format!(" (province {})", p.0),
                ScopeKey::Global | ScopeKey::Realm(_) => String::new(),
            };
            self.effect_failed(realm, format!("{source}{place}"), reason, events);
        }
    }

    // ---- ハッシュ ----

    /// `state_hash` に書く節 (ステート・県の修正値か、日次に評価する式があるシナリオだけ)。
    pub(crate) fn stats_hash_bytes(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.place_modifiers.len() as u64).to_le_bytes());
        for ((m, key), a) in &self.place_modifiers {
            out.extend_from_slice(&m.to_le_bytes());
            key.encode(out);
            a.encode(out);
        }
        for held in &self.held.modifiers {
            out.extend_from_slice(&(held.len() as u64).to_le_bytes());
            for (key, values) in held {
                key.encode(out);
                for v in values.iter() {
                    out.extend_from_slice(&v.raw().to_le_bytes());
                }
            }
        }
        for bases in &self.held.bases {
            out.extend_from_slice(&(bases.len() as u64).to_le_bytes());
            for v in bases {
                out.extend_from_slice(&v.raw().to_le_bytes());
            }
        }
    }
}

/// `total` を `n` 等分したうちの `k` 番目 (0 始まり)。端数は番号の小さいほうから 1 raw ずつ配るので、
/// 全部を足すと `total` に戻る。
fn split_share(total: Fixed, n: i64, k: i64) -> Fixed {
    let (q, r) = (total.raw() / n, total.raw() % n);
    let extra = if k < r.abs() { r.signum() } else { 0 };
    Fixed::from_milli(q + extra)
}

#[cfg(test)]
#[path = "stats_tests.rs"]
mod tests;
