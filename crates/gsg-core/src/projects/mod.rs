//! M7d-1: プロジェクト (日数をかけて進み、終わった日に効果が出る仕事)。
//!
//! # データ
//! 任意のファイル `data/projects.json` ([`PROJECTS_FILE`]) に書く。無いシナリオでは何も起きず、
//! `data_hash`・`state_hash`・セーブの中身は変わらない。
//!
//! ```json
//! {
//!   "groups": [ { "id": "construction", "slots": "1 + floor(realm.land_count / 10)" } ],
//!   "projects": [
//!     { "id": "build_factory", "group": "construction", "target_type": "state",
//!       "work": 120, "speed": "state.stat.construction_speed", "cost": 60, "refund_permille": 500,
//!       "available": "state.factories < 5",
//!       "on_complete": [
//!         { "effect": "set_variable", "variable": "state.factories", "value": "state.factories + 1" } ],
//!       "ai_weight": "10 - state.factories" }
//!   ]
//! }
//! ```
//!
//! - `groups`: 同時に進められる数 (枠) を分け合うまとまり。`slots` は数か `realm` の `fixed` の式
//!   (小数は切り捨て、0 より小さければ 0)。
//! - `projects`: `target_type` (対象の種類)・`work` (必要な量)・`speed` (1 日の進み)・`cost`・`refund_permille`・
//!   `visible`・`available`・`once`・`on_complete`・`on_cancel`・`ai_weight`・`ai_weight_by_profile`。
//!
//! 式と効果では、始めた陣営が `realm` と `root` に、対象が `state` か `province` に束縛される
//! (`target_type: "realm"` の相手国は `other`)。誤りはまとめて `LoadError::Script` で返す。
//!
//! # 進み方
//! [`SimCommand::StartProject`](crate::SimCommand::StartProject) で費用を全額払って始め、日次処理のたびに `speed` だけ進み、
//! `work` に届いた日に `on_complete` を実行する。対象の陸の県を 1 つでも占領されている間は止まる
//! ([`World::project_occupied_province`](crate::World::project_occupied_province))。`on_cancel` は、
//! [`SimCommand::CancelProject`](crate::SimCommand::CancelProject) で自分でやめたときと、対象を失って消えたときに実行する
//! (始めた陣営が脱落するか属国になって消えたときは実行しない)。
//!
//! # 決定論
//! プロジェクトの番号は id の昇順で決めるので、定義の書き順は処理の順・`state_hash`・セーブに影響しない
//! (書き順で決まるのは AI の同点と一覧の並びだけ)。進行中のものと完了した回数は `state_hash`
//! (`projects.json` があるときだけ足す節) と `WorldSave` (v12) の対象。

mod run;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::fixed::Fixed;
use crate::script::{Expr, ValueType};
use crate::scripted::{check_id, resolve_cost, CompileScope, CostDef, Ctx, Effect, EffectDef, Weight, MAX_ENTRIES};
use crate::stats::StrengthDef;
use crate::types::{ProvinceId, RealmId, StateId};
use crate::world::World;

pub use run::{ActiveProject, ProjectCancelReason};
pub(crate) use run::{ProjectKey, ProjectProgress};

/// プロジェクトの定義ファイル (アセットからの相対パス)。
pub const PROJECTS_FILE: &str = "data/projects.json";

// ---- ファイルの形 ----

/// `data/projects.json` の中身。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectsFile {
    #[serde(default)]
    pub groups: Vec<ProjectGroupDef>,
    #[serde(default)]
    pub projects: Vec<ProjectDef>,
}

/// `groups` の 1 要素。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectGroupDef {
    pub id: String,
    /// 同時に進められる数 (数か、`realm` の `fixed` の式)。
    pub slots: StrengthDef,
    /// 表示名のキー (省略時は `project_group.<id>`)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// `projects` の 1 要素。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectDef {
    pub id: String,
    pub group: String,
    #[serde(default)]
    pub target_type: ProjectTargetType,
    pub work: Fixed,
    /// 1 日の進み (省略時は 1)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<StrengthDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<CostDef>,
    #[serde(default)]
    pub refund_permille: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<String>,
    #[serde(default)]
    pub once: bool,
    #[serde(default)]
    pub on_complete: Vec<EffectDef>,
    #[serde(default)]
    pub on_cancel: Vec<EffectDef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_weight: Option<String>,
    #[serde(default)]
    pub ai_weight_by_profile: BTreeMap<String, String>,
    /// 表示名のキー (省略時は `project.<id>`)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// 対象の種類 (`target_type`)。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectTargetType {
    #[default]
    None,
    State,
    Province,
    Realm,
}

/// 対象そのもの。JSON では `"none"` か `{"state": 3}` の形。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectTarget {
    #[default]
    None,
    State(StateId),
    Province(ProvinceId),
    /// 相手国。
    Realm(RealmId),
}

impl ProjectTarget {
    pub fn target_type(self) -> ProjectTargetType {
        match self {
            ProjectTarget::None => ProjectTargetType::None,
            ProjectTarget::State(_) => ProjectTargetType::State,
            ProjectTarget::Province(_) => ProjectTargetType::Province,
            ProjectTarget::Realm(_) => ProjectTargetType::Realm,
        }
    }

    pub(crate) fn is_none(&self) -> bool {
        *self == ProjectTarget::None
    }
}

// ---- 検証済みの形 ----

/// 数か式 (型付け済み)。
#[derive(Clone, Debug)]
pub(crate) enum Amount {
    Value(Fixed),
    Expr(Expr),
}

/// グループ (検証済み)。
#[derive(Clone, Debug)]
pub struct ProjectGroup {
    pub id: String,
    /// 表示名のキー。
    pub name: String,
    pub(crate) slots: Amount,
}

/// プロジェクト (検証済み)。
#[derive(Clone, Debug)]
pub struct Project {
    pub id: String,
    /// 表示名のキー。
    pub name: String,
    /// 説明のキー (`project.<id>.desc`)。
    pub desc: String,
    /// [`Projects::groups`] の添字。
    pub group: usize,
    pub target_type: ProjectTargetType,
    /// 必要な量 (0 より大きい)。
    pub work: Fixed,
    /// 資源の添字ごとの費用。
    pub cost: Vec<Fixed>,
    pub refund_permille: u32,
    pub once: bool,
    pub(crate) speed: Amount,
    pub(crate) visible: Option<Expr>,
    pub(crate) available: Option<Expr>,
    pub(crate) on_complete: Vec<Effect>,
    pub(crate) on_cancel: Vec<Effect>,
    pub(crate) weight: Weight,
}

/// プロジェクトの静的データ (`data/projects.json`)。
#[derive(Clone, Debug, Default)]
pub struct Projects {
    /// ファイルがあったか。
    pub(crate) present: bool,
    /// `data_hash` に書く正規の並び (ファイルの内容を JSON にしたもの)。
    pub(crate) canonical: Vec<u8>,
    /// グループ (定義の順)。
    groups: Vec<ProjectGroup>,
    /// プロジェクト (id 昇順。添字がプロジェクトの番号)。
    projects: Vec<Project>,
    /// 定義の順に並べたプロジェクトの番号。
    order: Vec<usize>,
}

impl Projects {
    pub fn is_present(&self) -> bool {
        self.present
    }

    /// グループ (定義の順)。
    pub fn groups(&self) -> &[ProjectGroup] {
        &self.groups
    }

    pub fn group_index(&self, id: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.id == id)
    }

    /// プロジェクト (id 昇順。添字がプロジェクトの番号)。
    pub fn projects(&self) -> &[Project] {
        &self.projects
    }

    pub fn get(&self, project: usize) -> Option<&Project> {
        self.projects.get(project)
    }

    pub fn index(&self, id: &str) -> Option<usize> {
        self.projects.binary_search_by(|p| p.id.as_str().cmp(id)).ok()
    }

    /// プロジェクトの番号を定義の順に並べたもの (一覧の並びと、AI の同点の順)。
    pub fn definition_order(&self) -> &[usize] {
        &self.order
    }
}

// ---- ロード ----

/// 式から引くためのプロジェクトの id (番号の順)。
pub(crate) fn sorted_ids(file: &ProjectsFile) -> Vec<String> {
    let mut ids: Vec<String> = file.projects.iter().map(|p| p.id.clone()).collect();
    ids.sort_unstable();
    ids
}

fn amount(ctx: &mut Ctx<'_>, at: &str, def: &StrengthDef) -> Option<Amount> {
    match def {
        StrengthDef::Value(v) => Some(Amount::Value(*v)),
        StrengthDef::Expr(src) => ctx.expr(at, src, ValueType::Fixed).map(Amount::Expr),
    }
}

/// `projects.json` を検証して [`Projects`] にする (`events.json` を読んだ後に呼ぶ)。誤りはまとめて返す。
pub(crate) fn compile(world: &World, file: &ProjectsFile) -> Result<Projects, Vec<String>> {
    if file.groups.len() > MAX_ENTRIES || file.projects.len() > MAX_ENTRIES {
        return Err(vec![format!("groups と projects はそれぞれ {MAX_ENTRIES} 個までです")]);
    }
    let mut ctx = Ctx::for_loaded(world);
    let mut seen = BTreeSet::new();
    let mut groups = Vec::new();
    for g in &file.groups {
        check_id(&mut ctx.errors, &mut seen, "group", &g.id);
        if let Some(slots) = amount(&mut ctx, &format!("group `{}`.slots", g.id), &g.slots) {
            groups.push(ProjectGroup {
                id: g.id.clone(),
                name: g.name.clone().unwrap_or_else(|| format!("project_group.{}", g.id)),
                slots,
            });
        }
    }
    let mut seen = BTreeSet::new();
    let mut projects = Vec::new();
    for p in &file.projects {
        let at = format!("project `{}`", p.id);
        check_id(&mut ctx.errors, &mut seen, "project", &p.id);
        let group = file.groups.iter().position(|g| g.id == p.group);
        if group.is_none() {
            ctx.errors.push(format!("{at}: グループ `{}` は groups にありません", p.group));
        }
        if p.work <= Fixed::ZERO {
            ctx.errors.push(format!("{at}: work は 0 より大きい数にしてください ({})", p.work));
        }
        if p.refund_permille > 1000 {
            ctx.errors.push(format!("{at}: refund_permille は 0〜1000 です ({})", p.refund_permille));
        }
        let cost = resolve_cost(world, &at, &p.cost, &mut ctx.errors);
        ctx.scope = CompileScope {
            province: p.target_type == ProjectTargetType::Province,
            state: p.target_type == ProjectTargetType::State,
            other: p.target_type == ProjectTargetType::Realm,
        };
        let speed = match &p.speed {
            None => Some(Amount::Value(Fixed::ONE)),
            Some(def) => amount(&mut ctx, &format!("{at}.speed"), def),
        };
        let mut condition = |name: &str, src: &Option<String>| {
            src.as_ref().and_then(|s| ctx.expr(&format!("{at}.{name}"), s, ValueType::Bool))
        };
        let visible = condition("visible", &p.visible);
        let available = condition("available", &p.available);
        let on_complete = ctx.effects(&format!("{at}.on_complete"), &p.on_complete, 0);
        let on_cancel = ctx.effects(&format!("{at}.on_cancel"), &p.on_cancel, 0);
        let weight = ctx.weight(&at, &p.ai_weight, &p.ai_weight_by_profile);
        ctx.scope = CompileScope::default();
        // どちらかが無いときは、エラーを積んである。
        let (Some(group), Some(speed)) = (group, speed) else {
            continue;
        };
        projects.push(Project {
            id: p.id.clone(),
            name: p.name.clone().unwrap_or_else(|| format!("project.{}", p.id)),
            desc: format!("project.{}.desc", p.id),
            group,
            target_type: p.target_type,
            work: p.work,
            cost,
            refund_permille: p.refund_permille,
            once: p.once,
            speed,
            visible,
            available,
            on_complete,
            on_cancel,
            weight,
        });
    }
    if !ctx.errors.is_empty() {
        return Err(ctx.errors);
    }
    projects.sort_by(|a, b| a.id.cmp(&b.id));
    let mut out = Projects {
        present: true,
        canonical: serde_json::to_vec(file).unwrap_or_default(),
        groups,
        projects,
        order: Vec::new(),
    };
    out.order = file.projects.iter().filter_map(|p| out.index(&p.id)).collect();
    Ok(out)
}

#[cfg(test)]
#[path = "../projects_tests.rs"]
mod tests;
