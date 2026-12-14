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
//! - `ai_conditions`: AI の条件つきの判断。`default` か AI 方針の名前ごとに、宣戦 (`declare_war`) と
//!   編成 (`recruit`) を許す条件 (bool の式) を書く。偽の日は AI はその行動をしない。
//!
//! 式はすべて M4b-1 の式で、評価するときは対象の陣営が `realm` (と `this`) に束縛される。
//! ロード時に型を検査し、誤りは `LoadError::Script` で返す (`gsg-cli validate` も同じ)。
//!
//! # 効果 (`effects` の 1 要素。`"effect"` で種類を選ぶ)
//! - `add_resource` {`resource` (省略時は既定の資源), `amount`}: 資源を増減する (0 未満と上限を超えた分は切る)。
//! - `set_variable` {`variable`, `value`}: `readwrite` のカスタム変数 (realm か global スコープ) を書き換える。
//! - `reinforce_units` {`amount`}: 陣営の戦闘中でない部隊の兵力を `amount` ずつ戻す (種類の上限まで)。
//! - `spawn_units` {`unit_type`, `count`}: 陣営が持つ (所有して支配している) 戦闘のない陸のプロヴィンスの
//!   うち ID の最も小さいところに部隊を置く。無ければ支配しているだけのところ、それも無ければ失敗。
//! - `declare_war` / `make_peace` {`target`}: realm の式の相手と宣戦・講和する (検証は `SimCommand` と同じ)。
//! - `fire_event` {`event`}: イベントを起こす (trigger・once・cooldown は見ない)。
//! - `if` {`limit`, `then`, `else`}・`call` {`name`}。
//!
//! 効果の 1 つが失敗しても (式の評価の失敗・範囲外・コマンドの検証で拒否)、それだけを飛ばして
//! [`WorldEvent::ScriptEffectFailed`] を出し、残りの効果は続ける (決定論的)。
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

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::catalog::{is_valid_id, ResourceId, UnitTypeId};
use crate::fixed::Fixed;
use crate::script::{Access, Bindings, Compiler, Expr, ScopeKey, ScopeKind, Value, ValueType};
use crate::types::{CommandError, ProvinceKind, RealmId, WorldEvent};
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
    MakePeace {
        target: String,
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
        global: bool,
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
}

impl Scripted {
    pub fn is_present(&self) -> bool {
        self.present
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

struct Ctx<'a> {
    world: &'a World,
    profiles: BTreeSet<String>,
    effect_names: BTreeMap<String, u16>,
    event_ids: BTreeMap<String, u16>,
    errors: Vec<String>,
}

impl Ctx<'_> {
    fn expr(&mut self, at: &str, src: &str, want: ValueType) -> Option<Expr> {
        let world = self.world;
        let tag = |t: &str| world.realm_by_tag(t);
        let c = Compiler {
            script: &world.script,
            tag: &tag,
        };
        match c.compile_for_scope(src, ScopeKind::Realm) {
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

    fn weight(&mut self, at: &str, base: &Option<String>, by: &BTreeMap<String, String>) -> Weight {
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

    fn effects(&mut self, at: &str, defs: &[EffectDef], depth: u32) -> Vec<Effect> {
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
                let global = match decl.scope {
                    ScopeKind::Global => true,
                    ScopeKind::Realm => false,
                    s => {
                        self.errors.push(format!(
                            "{at}: `{variable}` は {} スコープです (効果で書けるのは realm と global だけ)",
                            s.name()
                        ));
                        return None;
                    }
                };
                let ty = decl.ty;
                let value = self.expr(&format!("{at}.value"), value, ty)?;
                Some(Effect::SetVariable { var, global, value })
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
            EffectDef::MakePeace { target } => {
                let target = self.expr(&format!("{at}.target"), target, ValueType::Realm)?;
                Some(Effect::MakePeace { target })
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
        }
    }
}

fn check_id(errors: &mut Vec<String>, seen: &mut BTreeSet<String>, kind: &str, id: &str) {
    if !is_valid_id(id) {
        errors.push(format!(
            "{kind} の id `{id}` は英小文字で始まり英小文字・数字・_ だけの 32 文字以内にしてください"
        ));
    }
    if !seen.insert(id.to_string()) {
        errors.push(format!("{kind} の id `{id}` が重複しています"));
    }
}

fn resolve_cost(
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
    let mut profiles: BTreeSet<String> = world.scenario.ai_profiles.keys().cloned().collect();
    profiles.insert("default".to_string());
    let mut ctx = Ctx {
        world,
        profiles,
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
        match crate::script::evaluate(self, expr, Bindings::realm(realm)) {
            Ok(Value::Bool(b)) => Ok(b),
            Ok(v) => Err(format!("bool 以外の値 {}", self.format_value(v))),
            Err(e) => Err(e.to_string()),
        }
    }

    fn eval_fixed(&self, realm: RealmId, expr: &Expr) -> Result<Fixed, String> {
        match crate::script::evaluate(self, expr, Bindings::realm(realm)) {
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

    fn weight_of(&self, realm: RealmId, w: &Weight) -> Result<Fixed, String> {
        let expr = self
            .ai_profile_name(realm)
            .and_then(|n| w.by_profile.get(n))
            .or(w.base.as_ref());
        match expr {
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

    fn fire_event(&mut self, realm: RealmId, event: u16, events: &mut Vec<WorldEvent>) {
        if self.pending_events.len() >= MAX_PENDING {
            events.push(WorldEvent::ScriptEffectFailed {
                realm,
                source: format!("event {}", self.scripted.events[usize::from(event)].id),
                reason: format!("保留中のイベントが上限 ({MAX_PENDING}) に達したので捨てました"),
            });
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

    fn run_effects(
        &mut self,
        realm: RealmId,
        effects: &[Effect],
        source: &str,
        depth: u32,
        events: &mut Vec<WorldEvent>,
    ) {
        for e in effects {
            if let Err(reason) = self.run_effect(realm, e, source, depth, events) {
                events.push(WorldEvent::ScriptEffectFailed {
                    realm,
                    source: source.to_string(),
                    reason,
                });
            }
        }
    }

    fn run_effect(
        &mut self,
        realm: RealmId,
        effect: &Effect,
        source: &str,
        depth: u32,
        events: &mut Vec<WorldEvent>,
    ) -> Result<(), String> {
        match effect {
            Effect::AddResource { resource, amount } => {
                let amount = self.eval_fixed(realm, amount)?;
                let have = self.stockpile_of(realm, *resource);
                let mut next = (have + amount).max(Fixed::ZERO);
                if let Some(max) = self.catalog.resource(*resource).and_then(|r| r.max) {
                    next = next.min(max.max(have));
                }
                self.add_stockpile_of(realm, *resource, next - have);
                Ok(())
            }
            Effect::SetVariable { var, global, value } => {
                let v = crate::script::evaluate(self, value, Bindings::realm(realm))
                    .map_err(|e| e.to_string())?;
                let decl = &self.script.variables()[*var as usize];
                crate::script::check_range(decl, v)?;
                let key = if *global {
                    ScopeKey::Global
                } else {
                    ScopeKey::Realm(realm)
                };
                if v == decl.default {
                    self.variables.remove(&(*var, key));
                } else {
                    self.variables.insert((*var, key), v);
                }
                Ok(())
            }
            Effect::ReinforceUnits { amount } => {
                let amount = self.eval_fixed(realm, amount)?;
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
                let t = self.eval_realm(realm, target)?;
                let (_, ev) = self.cmd_declare_war(realm, t).map_err(|e| e.to_string())?;
                events.extend(ev);
                Ok(())
            }
            Effect::MakePeace { target } => {
                let t = self.eval_realm(realm, target)?;
                let (_, ev) = self.cmd_make_peace(realm, t).map_err(|e| e.to_string())?;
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
                let branch = if self.eval_bool(realm, limit)? {
                    then
                } else {
                    otherwise
                };
                if depth >= MAX_EFFECT_DEPTH {
                    return Err("効果の入れ子が深すぎます".into());
                }
                self.run_effects(realm, branch, source, depth + 1, events);
                Ok(())
            }
            Effect::Call { effect } => {
                if depth >= MAX_EFFECT_DEPTH {
                    return Err("効果の入れ子が深すぎます".into());
                }
                let data = Arc::clone(&self.scripted);
                let (name, body) = &data.effects[usize::from(*effect)];
                let source = format!("{source} > {name}");
                self.run_effects(realm, body, &source, depth + 1, events);
                Ok(())
            }
        }
    }

    fn eval_realm(&self, realm: RealmId, expr: &Expr) -> Result<RealmId, String> {
        match crate::script::evaluate(self, expr, Bindings::realm(realm)) {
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
        // 1. 発火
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
                match self.eval_bool(realm, trigger) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(reason) => {
                        events.push(WorldEvent::ScriptEffectFailed {
                            realm,
                            source: format!("event {} trigger", ev.id),
                            reason,
                        });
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
