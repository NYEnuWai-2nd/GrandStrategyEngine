//! M7d-1: プロジェクトの進行 (始める・毎日の進み・やめる・AI) と、画面や道具が使う読み取り。

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use super::{whole_count, Amount, Project, ProjectTarget, ProjectTargetType, Projects};
use crate::catalog::ResourceId;
use crate::fixed::Fixed;
use crate::script::{evaluate_with_counts, Bindings, Expr, RealmCounts, ScopeKey, Value};
use crate::scripted::{Effect, EffectBudget};
use crate::stats::StatId;
use crate::types::{CommandError, ProvinceId, ProvinceKind, RealmId, StateId, WorldEvent};
use crate::world::World;

/// 進行中のプロジェクトの鍵 (陣営, プロジェクトの番号, 対象)。処理もセーブもこの昇順。
pub(crate) type ProjectKey = (RealmId, u16, ProjectTarget);

/// 進行中のプロジェクトの動的状態。止まっているかどうかは持たない (支配と所有から毎回求める)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectProgress {
    /// 進んだ量 (0 以上 `work` 未満)。
    pub progress: Fixed,
    /// 始めた日 (`GameClock::day_index`)。
    pub start_day: u64,
}

/// 進行中のプロジェクト 1 件 (読み取り用)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ActiveProject {
    pub realm: RealmId,
    /// プロジェクトの番号 ([`Projects::projects`] の添字)。
    pub project: usize,
    pub target: ProjectTarget,
    pub progress: Fixed,
    /// 始めた日 (`GameClock::day_index`)。
    pub start_day: u64,
}

/// 進行中のプロジェクトが、完了せずに消えた理由。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ProjectCancelReason {
    /// 自分でやめた (費用を返し、`on_cancel` を実行する)。
    Cancelled,
    /// 対象を失った (費用は返さず、`on_cancel` を実行する)。
    TargetLost,
    /// 始めた陣営が脱落したか、属国になった (費用は返さず、`on_cancel` も実行しない)。
    RealmGone,
}

impl ProjectCancelReason {
    /// 機械可読のコード。
    pub const fn code(self) -> &'static str {
        match self {
            ProjectCancelReason::Cancelled => "cancelled",
            ProjectCancelReason::TargetLost => "target_lost",
            ProjectCancelReason::RealmGone => "realm_gone",
        }
    }
}

/// その日の判定の結果 (進みは反映済みで、これから適用するもの)。
enum Verdict {
    Lost(ProjectCancelReason),
    Completed,
}

/// AI が選ぶ対象の候補 (陣営の ID が添字。それぞれ ID 昇順)。
struct TargetIndex {
    provinces: Vec<Vec<ProvinceId>>,
    states: Vec<Vec<StateId>>,
    /// 脱落していない独立した国。
    realms: Vec<RealmId>,
}

/// 始めた陣営と対象を束縛する。
fn bindings(realm: RealmId, target: ProjectTarget) -> Bindings {
    let mut b = Bindings::realm(realm);
    match target {
        ProjectTarget::None => {}
        ProjectTarget::State(s) => b.state = Some(s),
        ProjectTarget::Province(p) => b.province = Some(p),
        ProjectTarget::Realm(r) => b.other = Some(r),
    }
    b
}

impl World {
    // ---- 読み取り ----

    /// プロジェクトの定義 (静的データ)。
    pub fn projects(&self) -> &Projects {
        &self.projects
    }

    /// `realm` の進行中のプロジェクト ((番号, 対象) の昇順)。
    pub fn active_projects(&self, realm: RealmId) -> impl Iterator<Item = ActiveProject> + '_ {
        self.active_projects
            .range((realm, 0, ProjectTarget::None)..)
            .take_while(move |(&(r, ..), _)| r == realm)
            .map(|(&(realm, project, target), a)| ActiveProject {
                realm,
                project: usize::from(project),
                target,
                progress: a.progress,
                start_day: a.start_day,
            })
    }

    /// `realm` がプロジェクトを完了した回数。
    pub fn project_done_count(&self, realm: RealmId, project: usize) -> u32 {
        self.project_done.get(&(realm, project as u16)).copied().unwrap_or(0)
    }

    /// `realm` が進めているプロジェクトの数 (止まっているものも数える)。
    pub fn project_active_count(&self, realm: RealmId, project: usize) -> usize {
        self.active_projects(realm).filter(|a| a.project == project).count()
    }

    /// `realm` がグループの中で進めている数 (使っている枠。止まっているものも数える)。
    pub fn project_group_active(&self, realm: RealmId, group: usize) -> usize {
        self.active_projects(realm)
            .filter(|a| self.projects.projects[a.project].group == group)
            .count()
    }

    /// `realm` がグループで同時に進められる数 (枠)。式の評価に失敗したら、その理由。
    pub fn project_slots(&self, realm: RealmId, group: usize) -> Result<u32, String> {
        let g = self.projects.groups.get(group).ok_or("グループがありません")?;
        let v = self.eval_amount(&g.slots, Bindings::realm(realm), &OnceCell::new())?;
        Ok(whole_count(v))
    }

    /// 今日の 1 日の進み (0 以上。占領で止まっているかどうかは見ない)。式の評価に失敗したら、その理由。
    pub fn project_speed(&self, realm: RealmId, project: usize, target: ProjectTarget) -> Result<Fixed, String> {
        self.project_speed_with(realm, project, target, &OnceCell::new())
    }

    /// 1 日の進みの式が直接読む、宣言された数値 (M7c-2) と実体 (読む順、重複なし)。画面の「速さの内訳」用。
    /// 進みが定数か、集計の中だけで読むなら空。`if` の選ばれなかった側で読むものも含む。
    pub fn project_speed_stats(&self, realm: RealmId, project: usize, target: ProjectTarget) -> Vec<(StatId, ScopeKey)> {
        let Some(Amount::Expr(e)) = self.projects.get(project).map(|p| &p.speed) else {
            return Vec::new();
        };
        let mut reads = Vec::new();
        e.stat_reads(&mut reads);
        let counts = OnceCell::new();
        let mut out = Vec::new();
        for (stat, holder) in reads {
            let key = match evaluate_with_counts(self, holder, bindings(realm, target), &counts) {
                Ok(Value::Realm(r)) => ScopeKey::Realm(r),
                Ok(Value::State(s)) => ScopeKey::State(s),
                Ok(Value::Province(p)) => ScopeKey::Province(p),
                _ => continue,
            };
            if !out.contains(&(StatId(stat), key)) {
                out.push((StatId(stat), key));
            }
        }
        out
    }

    /// 今日の速さのままなら、あと何日で終わるか (進めていないものは、始めてからの日数)。
    /// 占領で止まっている・速さが 0・評価に失敗したときは `None`。
    pub fn project_remaining_days(&self, realm: RealmId, project: usize, target: ProjectTarget) -> Option<u64> {
        let p = self.projects.get(project)?;
        if self.project_occupied_province(realm, target).is_some() {
            return None;
        }
        let speed = self.project_speed(realm, project, target).ok()?;
        if speed <= Fixed::ZERO {
            return None;
        }
        let done = self
            .active_projects
            .get(&(realm, project as u16, target))
            .map_or(Fixed::ZERO, |a| a.progress);
        let left = u64::try_from(p.work.raw() - done.raw()).ok()?;
        Some(left.div_ceil(speed.raw().unsigned_abs()))
    }

    /// 対象の陸の県のうち、`realm` の陣営が支配していないもの (占領されている県) の、ID が最小の 1 つ。
    /// あれば、そのプロジェクトは止まっている。
    pub fn project_occupied_province(&self, realm: RealmId, target: ProjectTarget) -> Option<ProvinceId> {
        self.find_target_province(target, |p| !self.controls(realm, p))
    }

    /// 自分でやめたときに返る費用 (資源の添字ごと。上限で切る前の量)。
    pub fn project_refund(&self, project: usize) -> Vec<Fixed> {
        let Some(p) = self.projects.get(project) else {
            return Vec::new();
        };
        p.cost
            .iter()
            .map(|c| {
                let raw = i128::from(c.raw()) * i128::from(p.refund_permille) / 1000;
                Fixed::from_milli(i64::try_from(raw).unwrap_or(i64::MAX))
            })
            .collect()
    }

    /// `realm` が対象にできるもの (ID 昇順。対象の無いプロジェクトなら [`ProjectTarget::None`] の 1 つ)。
    /// `visible`・`available`・枠・費用は見ない。
    pub fn project_targets(&self, realm: RealmId, project: usize) -> Vec<ProjectTarget> {
        let Some(p) = self.projects.get(project) else {
            return Vec::new();
        };
        let all: Vec<ProjectTarget> = match p.target_type {
            ProjectTargetType::None => vec![ProjectTarget::None],
            ProjectTargetType::State => self.states.iter().map(|s| ProjectTarget::State(s.id)).collect(),
            ProjectTargetType::Province => {
                self.provinces.iter().map(|p| ProjectTarget::Province(p.id)).collect()
            }
            ProjectTargetType::Realm => self.realms.iter().map(|r| ProjectTarget::Realm(r.id)).collect(),
        };
        all.into_iter().filter(|&t| self.check_project_target(realm, t).is_ok()).collect()
    }

    /// 一覧に出すか (`visible` が真で、`once` で使い切っておらず、M7d-2 の取り除く施設が対象の場所にある)。
    pub fn project_visible(&self, realm: RealmId, project: usize, target: ProjectTarget) -> bool {
        let Some(p) = self.projects.get(project) else {
            return false;
        };
        if p.target_type != target.target_type() || (p.once && self.project_done_count(realm, project) > 0) {
            return false;
        }
        if let (Some(b), Some(place)) = (p.removes, target.place()) {
            if self.building_level(place, b) == 0 {
                return false;
            }
        }
        let counts = OnceCell::new();
        p.visible
            .as_ref()
            .is_none_or(|v| self.project_bool(v, bindings(realm, target), &counts).unwrap_or(false))
    }

    /// `realm` が `target` を対象に始められるか (できなければ理由)。
    pub fn project_check(&self, realm: RealmId, project: usize, target: ProjectTarget) -> Result<(), String> {
        let p = self.projects.get(project).ok_or("プロジェクトがありません")?;
        if p.target_type != target.target_type() {
            return Err("対象の種類が違います".into());
        }
        if realm.0 == 0 || self.realm(realm).is_none() {
            return Err("陣営がありません".into());
        }
        if self.realm(realm).is_some_and(|r| r.parent.is_some()) {
            return Err("宗主のいる陣営は始められません".into());
        }
        if self.match_outcome.is_some() {
            return Err("決着がついています".into());
        }
        if self.eliminated_realms.contains(&realm) {
            return Err("脱落しています".into());
        }
        if self.active_projects.contains_key(&(realm, project as u16, target)) {
            return Err("同じ対象で進めています".into());
        }
        self.check_project_once(realm, project, p)?;
        if self.project_group_active(realm, p.group) as u64 >= u64::from(self.project_slots(realm, p.group)?) {
            return Err("枠が空いていません".into());
        }
        self.check_project_target(realm, target)?;
        if let Some(place) = target.place().filter(|_| p.changes_buildings()) {
            self.check_project_buildings(p, target, &self.building_works(place.key()))?;
        }
        self.check_project_conditions(p, bindings(realm, target), &OnceCell::new())?;
        self.check_costs(realm, &p.cost).map_err(|e| e.to_string())
    }

    /// 枠・進行中のもの・始められるものの一覧 (コンソールの `projects` と `gsg-mcp` 用。`realm` 省略時は全陣営)。
    pub fn project_lines(&self, realm: Option<RealmId>) -> Vec<String> {
        let data = &self.projects;
        if !data.present {
            return vec!["このシナリオには projects.json がありません".to_string()];
        }
        let realms: Vec<RealmId> = match realm {
            Some(r) => vec![r],
            None => self.realms.iter().filter(|r| r.id.0 != 0 && r.parent.is_none()).map(|r| r.id).collect(),
        };
        let mut out = Vec::new();
        for r in realms {
            out.push(format!("{}:", self.realm_label(r)));
            for (g, group) in data.groups.iter().enumerate() {
                let slots = self.project_slots(r, g).map_or_else(|e| format!("? ({e})"), |n| n.to_string());
                out.push(format!("  {}: 進行中 {} / 枠 {slots}", group.id, self.project_group_active(r, g)));
                for a in self.active_projects(r).filter(|a| data.projects[a.project].group == g) {
                    let state = match self.project_occupied_province(r, a.target) {
                        Some(p) => format!("停止中 (県 {} を占領されている)", p.0),
                        None => self
                            .project_remaining_days(r, a.project, a.target)
                            .map_or_else(|| "進んでいない".to_string(), |d| format!("あと {d} 日")),
                    };
                    let work = data.projects[a.project].work;
                    let label = self.project_label(a.project, a.target);
                    out.push(format!("    進行中 {label}: {} / {work}、{state}", a.progress));
                }
                for &k in data.order.iter().filter(|&&k| data.projects[k].group == g) {
                    let id = &data.projects[k].id;
                    if data.projects[k].target_type == ProjectTargetType::None {
                        if self.project_visible(r, k, ProjectTarget::None) {
                            let state = self.project_check(r, k, ProjectTarget::None).err();
                            out.push(format!("    {id}: {}", state.unwrap_or_else(|| "始められる".to_string())));
                        }
                        continue;
                    }
                    let targets: Vec<String> = self
                        .project_targets(r, k)
                        .into_iter()
                        .filter(|&t| self.project_check(r, k, t).is_ok())
                        .map(|t| match t {
                            ProjectTarget::None => String::new(),
                            ProjectTarget::State(s) => s.0.to_string(),
                            ProjectTarget::Province(p) => p.0.to_string(),
                            ProjectTarget::Realm(x) => self.realm(x).map_or("?", |x| x.tag.as_str()).to_string(),
                        })
                        .collect();
                    let targets = if targets.is_empty() { "なし".to_string() } else { targets.join(", ") };
                    out.push(format!("    {id}: 始められる対象 {targets}"));
                }
            }
        }
        out
    }

    /// `once` のプロジェクトは 1 度しか完了できないので、完了した後だけでなく、別の対象で進めている間も始められない。
    fn check_project_once(&self, realm: RealmId, project: usize, p: &Project) -> Result<(), String> {
        if !p.once {
            return Ok(());
        }
        if self.project_done_count(realm, project) > 0 {
            return Err("完了済みです (1 回だけ)".into());
        }
        if self.project_active_count(realm, project) > 0 {
            return Err("別の対象で進めています (1 回だけ)".into());
        }
        Ok(())
    }

    fn check_project_conditions(
        &self,
        p: &Project,
        scope: Bindings,
        counts: &OnceCell<RealmCounts>,
    ) -> Result<(), String> {
        if let Some(v) = &p.visible {
            if !self.project_bool(v, scope, counts)? {
                return Err("条件を満たしていません (表示されない)".into());
            }
        }
        if let Some(a) = &p.available {
            if !self.project_bool(a, scope, counts)? {
                return Err("条件を満たしていません".into());
            }
        }
        Ok(())
    }

    /// 対象にできるか。県とステートは、陸の県のすべてを自陣営が所有し、支配していること。
    fn check_project_target(&self, realm: RealmId, target: ProjectTarget) -> Result<(), String> {
        match target {
            ProjectTarget::None => return Ok(()),
            ProjectTarget::State(s) => self.check_state(s).map_err(|e| e.to_string())?,
            ProjectTarget::Province(p) => self.check_province(p).map_err(|e| e.to_string())?,
            ProjectTarget::Realm(r) => {
                self.check_realm(r).map_err(|e| e.to_string())?;
                if r == realm {
                    return Err("自分の国は対象にできません".into());
                }
                if self.project_realm_gone(r) {
                    return Err("独立していないか、脱落した国は対象にできません".into());
                }
                return Ok(());
            }
        }
        if self.find_target_province(target, |p| !self.owns(realm, p)).is_some() {
            return Err("自国の領土ではありません".into());
        }
        if self.project_occupied_province(realm, target).is_some() {
            return Err("占領されています".into());
        }
        Ok(())
    }

    /// 対象の陸の県のうち、`pred` を満たす ID が最小の 1 つ (相手国が対象のものと、対象の無いものには無い)。
    fn find_target_province(&self, target: ProjectTarget, pred: impl Fn(ProvinceId) -> bool) -> Option<ProvinceId> {
        match target {
            ProjectTarget::None | ProjectTarget::Realm(_) => None,
            ProjectTarget::Province(p) => pred(p).then_some(p),
            ProjectTarget::State(s) => self
                .state(s)?
                .provinces
                .iter()
                .copied()
                .filter(|&p| self.province(p).is_some_and(|p| p.kind == ProvinceKind::Land) && pred(p))
                .min(),
        }
    }

    /// `realm` の陣営 (属国を含む) が所有しているか。
    fn owns(&self, realm: RealmId, p: ProvinceId) -> bool {
        self.top_realm(self.province_owner(p)) == realm
    }

    /// `realm` の陣営 (属国を含む) が支配しているか。
    fn controls(&self, realm: RealmId, p: ProvinceId) -> bool {
        self.province(p).and_then(|p| p.controller).is_some_and(|c| self.top_realm(c) == realm)
    }

    /// 独立していないか、脱落しているか。効果が日中に併合した国にはまだ脱落の印が無いので、土地と部隊も見る。
    fn project_realm_gone(&self, r: RealmId) -> bool {
        self.realm(r).is_none_or(|x| x.parent.is_some()) || self.eliminated_realms.contains(&r) || self.has_fallen(r)
    }

    /// M7d-2: 取り除く施設が足りないか。同じ場所で同じ施設を取り除いているもののうち、番号の小さいものから
    /// 今のレベルの数だけが残る。対象のすべての県を所有していることを確かめた後に呼ぶ (だから、同じ場所を
    /// 対象にしたほかの陣営のものは、どれも対象を失っていて、数えなくてよい)。
    fn removal_is_short(&self, (realm, k, target): ProjectKey) -> bool {
        let list = &self.projects.projects;
        let removes = list[usize::from(k)].removes;
        let (Some(b), Some(place)) = (removes, target.place()) else {
            return false;
        };
        let ahead = self
            .active_projects
            .range((realm, 0, ProjectTarget::None)..(realm, k, ProjectTarget::None))
            .filter(|(&(_, k, t), _)| t == target && list[usize::from(k)].removes == removes)
            .count();
        ahead as u64 >= u64::from(self.building_level(place, b))
    }

    /// 進行中のものが消えるか。`gone` は、陣営が独立を失ったか脱落したかの判定。
    fn project_loss(&self, key: ProjectKey, gone: impl Fn(RealmId) -> bool) -> Option<ProjectCancelReason> {
        let (realm, _, target) = key;
        if gone(realm) {
            return Some(ProjectCancelReason::RealmGone);
        }
        let lost = match target {
            ProjectTarget::Realm(r) => gone(r),
            _ => {
                self.find_target_province(target, |p| !self.owns(realm, p)).is_some() || self.removal_is_short(key)
            }
        };
        lost.then_some(ProjectCancelReason::TargetLost)
    }

    fn project_bool(&self, e: &Expr, scope: Bindings, counts: &OnceCell<RealmCounts>) -> Result<bool, String> {
        self.bool_result(evaluate_with_counts(self, e, scope, counts))
    }

    pub(crate) fn eval_amount(&self, a: &Amount, scope: Bindings, counts: &OnceCell<RealmCounts>) -> Result<Fixed, String> {
        match a {
            Amount::Value(v) => Ok(*v),
            Amount::Expr(e) => self.fixed_result(evaluate_with_counts(self, e, scope, counts)),
        }
    }

    fn project_speed_with(
        &self,
        realm: RealmId,
        project: usize,
        target: ProjectTarget,
        counts: &OnceCell<RealmCounts>,
    ) -> Result<Fixed, String> {
        let p = self.projects.get(project).ok_or("プロジェクトがありません")?;
        Ok(self.eval_amount(&p.speed, bindings(realm, target), counts)?.max(Fixed::ZERO))
    }

    // ---- コマンド ----

    fn project_by_id(&self, id: &str) -> Result<usize, CommandError> {
        self.projects.index(id).ok_or_else(|| CommandError::UnknownProject(id.to_string()))
    }

    /// `StartProject` の本体。
    pub(crate) fn cmd_start_project(
        &mut self,
        realm: RealmId,
        project: &str,
        target: ProjectTarget,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_realm(realm)?;
        let k = self.project_by_id(project)?;
        self.project_check(realm, k, target)
            .map_err(|reason| CommandError::ProjectUnavailable {
                project: project.to_string(),
                reason,
            })?;
        let data = Arc::clone(&self.projects);
        for (i, &c) in data.projects[k].cost.iter().enumerate() {
            if c > Fixed::ZERO {
                self.add_stockpile_of(realm, ResourceId(i as u16), -c);
            }
        }
        self.active_projects.insert(
            (realm, k as u16, target),
            ProjectProgress {
                progress: Fixed::ZERO,
                start_day: self.clock.day_index(),
            },
        );
        Ok((
            format!("{} が {} を始めました", self.realm_label(realm), self.project_label(k, target)),
            vec![WorldEvent::ProjectStarted {
                realm,
                project: project.to_string(),
                target,
            }],
        ))
    }

    /// `CancelProject` の本体。
    pub(crate) fn cmd_cancel_project(
        &mut self,
        realm: RealmId,
        project: &str,
        target: ProjectTarget,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_realm(realm)?;
        let k = self.project_by_id(project)?;
        let key = (realm, k as u16, target);
        if !self.active_projects.contains_key(&key) {
            return Err(CommandError::ProjectNotActive(project.to_string()));
        }
        for (i, back) in self.project_refund(k).into_iter().enumerate() {
            let r = ResourceId(i as u16);
            let have = self.stockpile_of(realm, r);
            let mut next = have + back;
            if let Some(max) = self.catalog.resource(r).and_then(|r| r.max) {
                next = next.min(max.max(have));
            }
            self.add_stockpile_of(realm, r, next - have);
        }
        let mut events = Vec::new();
        self.drop_project(key, ProjectCancelReason::Cancelled, &mut events);
        Ok((
            format!("{} が {} をやめました", self.realm_label(realm), self.project_label(k, target)),
            events,
        ))
    }

    fn project_label(&self, project: usize, target: ProjectTarget) -> String {
        let id = &self.projects.projects[project].id;
        match target {
            ProjectTarget::None => format!("プロジェクト {id}"),
            ProjectTarget::State(s) => {
                format!("プロジェクト {id} (ステート {} {})", s.0, self.state(s).map_or("?", |s| s.name.as_str()))
            }
            ProjectTarget::Province(p) => {
                format!("プロジェクト {id} (県 {} {})", p.0, self.province(p).map_or("?", |p| p.name.as_str()))
            }
            ProjectTarget::Realm(r) => format!("プロジェクト {id} (相手国 {})", self.realm_label(r)),
        }
    }

    // ---- 日次処理 ----

    /// 進行中のものを完了せずに消す。始めた陣営が無くなったとき以外は、`on_cancel` を実行する。
    fn drop_project(&mut self, key: ProjectKey, reason: ProjectCancelReason, events: &mut Vec<WorldEvent>) {
        self.active_projects.remove(&key);
        let data = Arc::clone(&self.projects);
        let p = &data.projects[usize::from(key.1)];
        events.push(WorldEvent::ProjectCancelled {
            realm: key.0,
            project: p.id.clone(),
            target: key.2,
            reason,
        });
        if reason != ProjectCancelReason::RealmGone {
            self.run_project_effects(key, &p.on_cancel, &format!("project {} on_cancel", p.id), events);
        }
    }

    fn run_project_effects(
        &mut self,
        (realm, _, target): ProjectKey,
        effects: &[Effect],
        source: &str,
        events: &mut Vec<WorldEvent>,
    ) {
        self.run_effects_in(bindings(realm, target), effects, source, 0, &mut EffectBudget::new(), events);
    }

    /// 日次処理: 進行中のプロジェクトを進める (決着後は何もしない)。
    ///
    /// 1. すべてについて、消えるか・止まっているか・進むかを判定し、進みを足す。完了の効果はまだ実行しないので、
    ///    ほかの完了によってその日の進みが変わることはない。
    /// 2. 消滅と完了を (陣営, 番号, 対象) の昇順に適用する。前に適用した効果で陣営や対象や取り除く施設 (M7d-2) が
    ///    失われていることがあるので、直前に確かめ直す。
    pub(crate) fn run_projects(&mut self, events: &mut Vec<WorldEvent>) {
        if self.active_projects.is_empty() || self.match_outcome.is_some() {
            return;
        }
        let data = Arc::clone(&self.projects);
        let keys: Vec<ProjectKey> = self.active_projects.keys().copied().collect();
        // 1. の間は県の支配と部隊が変わらないので、Realm ごとの集計を使い回せる。
        let counts = OnceCell::new();
        let mut verdicts: Vec<(ProjectKey, Verdict)> = Vec::new();
        for key in keys {
            let (realm, k, target) = key;
            // 脱落の印は、この日の脱落の判定で更新されたばかりなので、土地と部隊は数え直さない。
            let gone = |r: RealmId| {
                self.realm(r).is_none_or(|x| x.parent.is_some()) || self.eliminated_realms.contains(&r)
            };
            if let Some(reason) = self.project_loss(key, gone) {
                verdicts.push((key, Verdict::Lost(reason)));
                continue;
            }
            if self.project_occupied_province(realm, target).is_some() {
                continue;
            }
            let p = &data.projects[usize::from(k)];
            let speed = match self.project_speed_with(realm, usize::from(k), target, &counts) {
                Ok(v) => v,
                Err(reason) => {
                    self.effect_failed(realm, format!("project {} speed", p.id), reason, events);
                    continue;
                }
            };
            if let Some(a) = self.active_projects.get_mut(&key) {
                // 余った分は捨てる (次へ持ち越さない)。
                a.progress += speed.min(p.work - a.progress);
                if a.progress >= p.work {
                    verdicts.push((key, Verdict::Completed));
                }
            }
        }
        for (key, verdict) in verdicts {
            if !self.active_projects.contains_key(&key) {
                continue;
            }
            let (realm, k, target) = key;
            let judged = match verdict {
                Verdict::Lost(reason) => Some(reason),
                Verdict::Completed => None,
            };
            let loss = self.project_loss(key, |r| self.project_realm_gone(r)).or(judged);
            if let Some(reason) = loss {
                self.drop_project(key, reason, events);
                continue;
            }
            let p = &data.projects[usize::from(k)];
            self.active_projects.remove(&key);
            let done = self.project_done.entry((realm, k)).or_insert(0);
            *done = done.saturating_add(1);
            events.push(WorldEvent::ProjectCompleted {
                realm,
                project: p.id.clone(),
                target,
            });
            self.finish_project_buildings(p, target, events);
            self.run_project_effects(key, &p.on_complete, &format!("project {} on_complete", p.id), events);
        }
    }

    /// 日次処理: AI の最上位陣営が、始められるプロジェクトと対象の組のうち `ai_weight` が最大で 0 より大きいものを
    /// 1 日に 1 つ始める (同点は定義の順、次に対象の ID が小さい順)。AI は自分からはやめない。
    pub(crate) fn run_ai_projects(&mut self, events: &mut Vec<WorldEvent>) {
        if self.projects.projects.is_empty() || self.match_outcome.is_some() {
            return;
        }
        let data = Arc::clone(&self.projects);
        let ai: Vec<RealmId> = self
            .ai_realms
            .iter()
            .copied()
            .filter(|&r| self.realm(r).is_some_and(|x| x.parent.is_none()) && !self.eliminated_realms.contains(&r))
            .collect();
        // 始めるときには効果を実行しないので、県の支配・所有と部隊はこの間変わらず、候補と集計を使い回せる。
        let counts = OnceCell::new();
        let index: OnceCell<TargetIndex> = OnceCell::new();
        // M7d-2: 場所ごとの、施設を増減させる進行中のプロジェクト (始めるたびに足す)。
        let mut works: BTreeMap<ProjectTarget, Vec<u16>> = BTreeMap::new();
        if data.changes_buildings {
            for &(_, k, target) in self.active_projects.keys() {
                if data.projects[usize::from(k)].changes_buildings() {
                    works.entry(target).or_default().push(k);
                }
            }
        }
        for realm in ai {
            let free: Vec<bool> = (0..data.groups.len())
                .map(|g| {
                    let slots = self.eval_amount(&data.groups[g].slots, Bindings::realm(realm), &counts);
                    slots.is_ok_and(|v| v.floor_int() > self.project_group_active(realm, g) as i64)
                })
                .collect();
            let mut best: Option<(Fixed, usize, ProjectTarget)> = None;
            for &k in &data.order {
                let p = &data.projects[k];
                // 枠・費用・`once` は対象によらないので、対象を調べる前に飛ばす。
                if !free[p.group]
                    || self.check_costs(realm, &p.cost).is_err()
                    || self.check_project_once(realm, k, p).is_err()
                {
                    continue;
                }
                let mut consider = |target: ProjectTarget| {
                    if self.active_projects.contains_key(&(realm, k as u16, target)) {
                        return;
                    }
                    let place_works = works.get(&target).map_or(&[][..], Vec::as_slice);
                    if self.check_project_buildings(p, target, place_works).is_err() {
                        return;
                    }
                    let scope = bindings(realm, target);
                    if self.check_project_conditions(p, scope, &counts).is_err() {
                        return;
                    }
                    let weight = match self.weight_expr(realm, &p.weight) {
                        None => Ok(Fixed::ONE),
                        Some(e) => self.fixed_result(evaluate_with_counts(self, e, scope, &counts)),
                    };
                    // 定義の順・対象の ID の昇順に見ているので、厳密に大きいときだけ入れ替えれば同点は先の方になる。
                    if let Ok(w) = weight {
                        if w > Fixed::ZERO && best.is_none_or(|(b, ..)| w > b) {
                            best = Some((w, k, target));
                        }
                    }
                };
                let i = usize::from(realm.0);
                match p.target_type {
                    ProjectTargetType::None => consider(ProjectTarget::None),
                    ProjectTargetType::State => {
                        let index = index.get_or_init(|| self.project_target_index());
                        index.states[i].iter().for_each(|&s| consider(ProjectTarget::State(s)));
                    }
                    ProjectTargetType::Province => {
                        let index = index.get_or_init(|| self.project_target_index());
                        index.provinces[i].iter().for_each(|&p| consider(ProjectTarget::Province(p)));
                    }
                    ProjectTargetType::Realm => {
                        let index = index.get_or_init(|| self.project_target_index());
                        let others = index.realms.iter().filter(|&&r| r != realm);
                        others.for_each(|&r| consider(ProjectTarget::Realm(r)));
                    }
                }
            }
            if let Some((_, k, target)) = best {
                match self.cmd_start_project(realm, &data.projects[k].id, target) {
                    Ok((_, ev)) => {
                        events.extend(ev);
                        if data.projects[k].changes_buildings() {
                            works.entry(target).or_default().push(k as u16);
                        }
                    }
                    Err(e) => events.push(WorldEvent::AiCommandFailed {
                        realm,
                        reason: e.to_string(),
                    }),
                }
            }
        }
    }

    /// 全陣営ぶんの対象の候補を、県を 1 回走査して作る ([`World::check_project_target`] と同じ条件)。
    fn project_target_index(&self) -> TargetIndex {
        let tops = self.top_realm_table();
        let n = self.realms.len();
        // 所有と支配が同じ陣営の陸の県の、その陣営。
        let holder: Vec<Option<RealmId>> = self
            .provinces
            .iter()
            .map(|p| {
                let owner = World::top_of(&tops, self.province_owner(p.id));
                let held = p.id.0 != 0
                    && p.kind == ProvinceKind::Land
                    && owner.0 != 0
                    && p.controller.is_some_and(|c| World::top_of(&tops, c) == owner);
                held.then_some(owner)
            })
            .collect();
        let mut out = TargetIndex {
            provinces: vec![Vec::new(); n],
            states: vec![Vec::new(); n],
            realms: self
                .realms
                .iter()
                .map(|r| r.id)
                .filter(|&r| r.0 != 0 && !self.project_realm_gone(r))
                .collect(),
        };
        for (p, h) in self.provinces.iter().zip(&holder) {
            if let Some(h) = h {
                out.provinces[usize::from(h.0)].push(p.id);
            }
        }
        for s in self.states.iter().skip(1) {
            let mut land = s
                .provinces
                .iter()
                .filter(|p| self.province(**p).is_some_and(|p| p.kind == ProvinceKind::Land))
                .map(|p| holder[usize::from(p.0)]);
            if let Some(Some(first)) = land.next() {
                if land.all(|h| h == Some(first)) {
                    out.states[usize::from(first.0)].push(s.id);
                }
            }
        }
        out
    }

    /// `state_hash` に書く節 (`projects.json` があるときだけ呼ばれる)。
    pub(crate) fn projects_hash_bytes(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.active_projects.len() as u64).to_le_bytes());
        for (&(realm, k, target), a) in &self.active_projects {
            out.extend_from_slice(&realm.0.to_le_bytes());
            out.extend_from_slice(&k.to_le_bytes());
            let (kind, id) = match target {
                ProjectTarget::None => (0u8, 0),
                ProjectTarget::State(s) => (1, s.0),
                ProjectTarget::Province(p) => (2, p.0),
                ProjectTarget::Realm(r) => (3, r.0),
            };
            out.push(kind);
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&a.progress.raw().to_le_bytes());
            out.extend_from_slice(&a.start_day.to_le_bytes());
        }
        out.extend_from_slice(&(self.project_done.len() as u64).to_le_bytes());
        for (&(realm, k), &n) in &self.project_done {
            out.extend_from_slice(&realm.0.to_le_bytes());
            out.extend_from_slice(&k.to_le_bytes());
            out.extend_from_slice(&n.to_le_bytes());
        }
    }
}
