//! 資源・編成・勝敗 (M4a Step 3)。補充 (資源を払う回復) は `combat.rs` の `recover_units`。
//!
//! ## 有効・無効
//! - **資源の仕組み** (収入・補充の費用・`RecruitUnit`) は、`scenario.json` の `rules` に資源のルール
//!   (`initial_stockpile` / `max_stockpile` / `base_daily_income` / `province_daily_income` /
//!   `reinforce_cost_per_strength` / `recruit_cost` / `recruit_initial_strength`) が 1 つでもあるか、
//!   `realms.json` に `stockpile` があるときだけ有効 ([`World::resources_enabled`])。無効なら資源は
//!   常に 0 のままで、`RecruitUnit` は [`CommandError::RecruitDisabled`] になる (M3c の挙動のまま)。
//! - **勝敗判定** は `rules.victory_land_ratio` があるときだけ ([`Rules::victory_enabled`](crate::Rules::victory_enabled))。
//!
//! ## 日次処理 ([`World::run_daily`]。日付が変わった tick の最後、1 日ずつ)
//! 1. **収入**: 陸プロヴィンスを直接支配している Realm (最上位でなくてもよい) が
//!    `base_daily_income + province_daily_income × 支配数` を得る。`max_stockpile` で頭打ち。
//!    陸地を 1 つも支配していない Realm は基本収入も得ない (滅亡扱い)。
//! 2. **補充**: 兵力の回復 (`recover_units`)。費用があれば所有国の資源から払う。
//! 3. **降伏・脱落**: 画面の 1 行は「AI の陣営は陸地をすべて失うと降伏して滅び、その県は占領している
//!    陣営のものになる（プレイヤーは部隊が残る限り戦える）」。
//!    - **陸地を失う** = 陣営 (最上位 Realm と傀儡) が陸地 (`Land`) を 1 つも**支配**していない
//!      (他陣営の占領地を支配していれば陸地がある)。
//!    - **滅ぶ** (降伏): AI の陣営 (最上位 Realm が [`World::is_ai`]。判定する日の値) は陸地を失った日に、
//!      部隊が残っていても滅ぶ。AI でない (プレイヤーの) 陣営は M4a Step 7 のまま、陸地も部隊も
//!      無くなったとき ([`World::is_realm_eliminated`]) だけ滅ぶ。部隊が残る間は戦い続け、占領された
//!      自領は占領のまま (奪い返せる)。
//!    - 滅んだ陣営の後始末 (最上位陣営を `RealmId` 昇順。陣営ごとにイベントも次の順):
//!      [`WorldEvent::RealmEliminated`] (初めてのときだけ) → 陣営の Realm (傀儡を含む) が所有し他陣営が
//!      支配している陸地を、その支配者 (直接の Realm。割譲講和と同じ) の所有にする
//!      (`ProvinceOwnerChanged` を州 ID 昇順 → 正規化の `StateOwnerChanged`。本来の首都も移る。滅んだ陣営の
//!      本来の首都はその後の講和でも割譲できる [`World::is_uncedable`]) → 陣営の部隊 (傀儡の部隊を含む) を
//!      `UnitDisbanded` で解散 (`UnitId` 昇順。AI の目標の記憶も消す) → 陣営の戦争をすべて白紙で終える
//!      (`WarEnded`。戦争の組の昇順。停戦は作らない。開始日と講和の提案も消える) → 戦闘の整理 →
//!      所有が移った県に取り残された (入れなくなった) 他陣営の部隊の追放 (`UnitExpelled`、行き場が無ければ
//!      解散。ほかの土地の部隊・占領には触れない)。降伏で別の陣営の部隊が行き場なく
//!      解散され、その陣営も滅ぶことがあるので、後始末の要る陣営が無くなるまで繰り返す。
//!    - 傀儡は宗主と運命を共にする: 陣営の陸地には傀儡の支配地も数えるので、宗主が滅ぶとき傀儡にも陸地は
//!      無い。傀儡の部隊は解散し、所有地は支配者へ移る。宗主関係はそのまま残す (`RealmEliminated` は
//!      最上位陣営にだけ出す)。
//!    - 滅んだ陣営は陸地も部隊も無いので [`World::is_realm_eliminated`] を満たす (判定はこの 1 か所に置き、
//!      AI・終局判定・GUI が使う)。印は [`World::eliminated_realms`] に残す (`state_hash` と `WorldSave` の
//!      対象。セーブ形式は変わらない)。開発者コマンドなどで陸地か部隊が戻った陣営は印を外す (イベントは
//!      出さない)。ただし AI の陣営は部隊だけ戻っても陸地が無ければ、次の日次処理でまた降伏する
//!      (部隊は解散され、`RealmEliminated` も出直す)。最上位でなくなった Realm の印も外す。滅んだ陣営は所有地を持たないので臨時首都も無い。
//! 4. **勝敗判定** (未決着のときだけ): 最上位陣営ごとの陸地の支配率 ([`World::side_land_ratio`])
//!    → 脱落していない陣営が 1 つだけ → `max_days` の順に判定する。決着したら `MatchEnded` を出して [`World::match_outcome`]
//!    に記録し、以後は判定しない (シミュレーションは止めない)。
//! 5. **NPC AI** (未決着のときだけ。M4a Step 4、[`crate::ai`])。
//!
//! 陸プロヴィンスは `ProvinceKind::Land` (`ProvinceId(0)` と通行不可は数えない)。支配は `controller`。

use std::collections::BTreeSet;

use crate::catalog::{ResourceId, UnitTypeId};
use crate::cession::PeaceTerms;
use crate::fixed::Fixed;
use crate::types::{
    CommandError, MatchEndReason, MatchOutcome, ProvinceId, ProvinceKind, RealmId, UnitId,
    WorldEvent,
};
use crate::world::World;

impl World {
    // ---- 読み取り ----

    /// 資源の仕組みが有効か (モジュール説明を参照)。
    pub fn resources_enabled(&self) -> bool {
        self.scenario.rules.resource_rules_specified()
            || self.catalog.resources_declared
            || self.initial_stockpiles.iter().any(Option::is_some)
    }

    /// M4d: Realm の資源 `resource` の量 (存在しない Realm・資源は 0)。
    pub fn stockpile_of(&self, realm: RealmId, resource: ResourceId) -> Fixed {
        if resource.0 == 0 {
            return self.stockpile(realm);
        }
        self.extra_stockpiles
            .get(usize::from(realm.0))
            .and_then(|v| v.get(usize::from(resource.0) - 1))
            .copied()
            .unwrap_or(Fixed::ZERO)
    }

    /// M4d: 資源 `resource` を `delta` だけ増減する (内部用)。
    pub(crate) fn add_stockpile_of(&mut self, realm: RealmId, resource: ResourceId, delta: Fixed) {
        if resource.0 == 0 {
            self.add_stockpile(realm, delta);
            return;
        }
        let (i, k) = (usize::from(realm.0), usize::from(resource.0) - 1);
        if self.extra_stockpiles.len() <= i {
            self.extra_stockpiles.resize(i + 1, Vec::new());
        }
        let row = &mut self.extra_stockpiles[i];
        if row.len() <= k {
            row.resize(k + 1, Fixed::ZERO);
        }
        row[k] += delta;
    }

    /// M4d: 資源の費用の列 (資源の添字ごと) を払えるか。払えなければ最初に足りない資源のエラー。
    pub(crate) fn check_costs(&self, realm: RealmId, costs: &[Fixed]) -> Result<(), CommandError> {
        for (i, &need) in costs.iter().enumerate() {
            if need <= Fixed::ZERO {
                continue;
            }
            let r = ResourceId(i as u16);
            let have = self.stockpile_of(realm, r);
            if have < need {
                return Err(if i == 0 {
                    CommandError::InsufficientStockpile { realm, need, have }
                } else {
                    CommandError::InsufficientResource {
                        realm,
                        resource: self.catalog.resources[i].id.clone(),
                        need,
                        have,
                    }
                });
            }
        }
        Ok(())
    }

    /// Realm の資源 (存在しない Realm・無効時は 0)。
    pub fn stockpile(&self, realm: RealmId) -> Fixed {
        self.stockpiles
            .get(usize::from(realm.0))
            .copied()
            .unwrap_or(Fixed::ZERO)
    }

    /// 資源を `delta` だけ増減する (内部用。検証は呼び出し側)。
    pub(crate) fn add_stockpile(&mut self, realm: RealmId, delta: Fixed) {
        let i = usize::from(realm.0);
        if self.stockpiles.len() <= i {
            self.stockpiles.resize(i + 1, Fixed::ZERO);
        }
        self.stockpiles[i] += delta;
    }

    /// 決着 (未決着なら `None`)。
    pub fn match_outcome(&self) -> Option<&MatchOutcome> {
        self.match_outcome.as_ref()
    }

    /// 勝敗判定の分母になる陸プロヴィンスの数 (`ProvinceKind::Land`、ID 0 を除く)。
    pub fn land_province_count(&self) -> u32 {
        let n = self
            .provinces
            .iter()
            .filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land)
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// 各 Realm が **直接** 支配する陸プロヴィンスの数 (`index == RealmId.0`)。
    pub fn controlled_land_counts(&self) -> Vec<u32> {
        let mut counts = vec![0u32; self.realms.len()];
        for p in &self.provinces {
            if p.id.0 == 0 || p.kind != ProvinceKind::Land {
                continue;
            }
            if let Some(slot) = p.controller.and_then(|c| counts.get_mut(usize::from(c.0))) {
                *slot += 1;
            }
        }
        counts
    }

    /// 各 **最上位陣営** が支配する陸プロヴィンスの数 (`index == RealmId.0`。最上位でない Realm と
    /// 無所属は 0)。陣営の支配地は、controller の最上位 Realm がその陣営であるプロヴィンス。
    pub fn side_land_counts(&self) -> Vec<u32> {
        let tops = self.top_realm_table();
        let mut counts = vec![0u32; self.realms.len()];
        for (r, &n) in self.controlled_land_counts().iter().enumerate() {
            let top = Self::top_of(&tops, RealmId(r as u16));
            if top.0 != 0 {
                if let Some(slot) = counts.get_mut(usize::from(top.0)) {
                    *slot += n;
                }
            }
        }
        counts
    }

    /// 脱落の判定 (M4a Step 7。モジュール説明の 3.): `realm` の最上位 Realm の陣営が陸地 (`Land`) を
    /// 1 つも支配せず、陣営のユニット (所有者の最上位がその陣営) も 1 つもない。無所属 (ID 0) と
    /// 存在しない Realm は `false`。AI の敵の判定・終局の `Elimination`・GUI の敗北画面がこの関数を使う。
    pub fn is_realm_eliminated(&self, realm: RealmId) -> bool {
        let side = self.top_realm(realm);
        if side.0 == 0 || self.realm(side).is_none() {
            return false;
        }
        let tops = self.top_realm_table();
        let has_land = self.provinces.iter().any(|p| {
            p.id.0 != 0
                && p.kind == ProvinceKind::Land
                && p.controller.is_some_and(|c| Self::top_of(&tops, c) == side)
        });
        !has_land && !self.units.iter().any(|u| Self::top_of(&tops, u.owner) == side)
    }

    /// `RealmEliminated` を出し済みの陣営 (動的状態。`RealmId` 昇順)。
    pub fn eliminated_realms(&self) -> &BTreeSet<RealmId> {
        &self.eliminated_realms
    }

    /// 陣営 (`side` の最上位 Realm) の陸地の支配率 = 支配数 ÷ 全陸プロヴィンス数 (`Fixed`、切り捨て)。
    /// 陸プロヴィンスが無ければ 0。
    pub fn side_land_ratio(&self, side: RealmId) -> Fixed {
        let total = self.land_province_count();
        let top = self.top_realm(side);
        let count = self
            .side_land_counts()
            .get(usize::from(top.0))
            .copied()
            .unwrap_or(0);
        Fixed::checked_ratio(i64::from(count), i64::from(total)).unwrap_or(Fixed::ZERO)
    }

    /// Realm の 1 日あたりの収入 (既定の資源。資源の仕組みが無効なら 0。上限による頭打ちは含まない)。
    pub fn daily_income(&self, realm: RealmId) -> Fixed {
        self.daily_income_of(realm, ResourceId::MAIN)
    }

    /// M4d: Realm の資源 `resource` の 1 日あたりの収入 (上限による頭打ちは含まない)。
    pub fn daily_income_of(&self, realm: RealmId, resource: ResourceId) -> Fixed {
        if !self.resources_enabled() || realm.0 == 0 {
            return Fixed::ZERO;
        }
        let count = self
            .controlled_land_counts()
            .get(usize::from(realm.0))
            .copied()
            .unwrap_or(0);
        self.income_for(realm, resource, count, self.place_income_delta(realm, resource).0)
    }

    /// M4d: 陸地 1 つが支配者にもたらす 1 日あたりの量 (資源の添字ごと。`province_daily_income` と
    /// その土地の `production` の和。`base_daily_income` は含まない)。GUI の県ビュー用。
    /// M7c-2: ステートと県の修正値 (`resource_income`) を合成した値。
    pub fn province_daily_yield(&self, province: ProvinceId) -> Vec<Fixed> {
        if self.modifiers.place_income {
            return (0..self.catalog.resources.len())
                .map(|i| self.province_income(province, ResourceId(i as u16)).0)
                .collect();
        }
        let mut out: Vec<Fixed> = self.catalog.resources.iter().map(|r| r.province_daily_income).collect();
        if let Some(list) = self.province_production.get(usize::from(province.0)) {
            for &(rid, v) in list {
                if let Some(slot) = out.get_mut(usize::from(rid.0)) {
                    *slot += v;
                }
            }
        }
        out
    }

    /// M5a: 修正値 (`resource_income`) を合成する前の 1 日の収入 (内訳の基礎値)。
    pub fn base_daily_income_of(&self, realm: RealmId, resource: ResourceId) -> Fixed {
        if !self.resources_enabled() || realm.0 == 0 {
            return Fixed::ZERO;
        }
        let count = self
            .controlled_land_counts()
            .get(usize::from(realm.0))
            .copied()
            .unwrap_or(0);
        self.raw_income_for(realm, resource, count)
    }

    /// 収入 = `base_daily_income + province_daily_income × 支配数 + 支配している土地の production` に
    /// M5a の `resource_income` を合成した値 (陸地を 1 つも支配していなければ 0)。
    /// `places` は、ステートと県の修正値による県の産出の増減の合計 (M7c-2。[`World::place_income_deltas`])。
    fn income_for(&self, realm: RealmId, resource: ResourceId, count: u32, places: Fixed) -> Fixed {
        if count == 0 {
            return Fixed::ZERO;
        }
        let raw = self.raw_income_for(realm, resource, count);
        self.modified_value_in(
            realm,
            None,
            crate::modifiers::ModifierTarget::with_resource(
                crate::modifiers::ModifierKind::ResourceIncome,
                resource,
            ),
            raw,
            places,
        )
    }

    fn raw_income_for(&self, realm: RealmId, resource: ResourceId, count: u32) -> Fixed {
        if count == 0 {
            return Fixed::ZERO;
        }
        let Some(r) = self.catalog.resource(resource) else {
            return Fixed::ZERO;
        };
        let mut income = r.base_daily_income + r.province_daily_income.mul_int(i64::from(count));
        if self.has_production {
            for p in &self.provinces {
                if p.controller != Some(realm) || p.kind != ProvinceKind::Land {
                    continue;
                }
                for &(rid, v) in &self.province_production[usize::from(p.id.0)] {
                    if rid == resource {
                        income += v;
                    }
                }
            }
        }
        income
    }

    /// `RecruitUnit { owner, province }` が今できるか (状態は変えない。GUI のボタンの可否・理由用)。
    ///
    /// 条件: 資源の仕組みが有効・`owner` が実在 (無所属以外)・`province` が陸地で `controller == Some(owner)`
    /// (直接の支配。宗主の土地では編成できない)・`rules.recruit_in_occupied` が偽 (既定) なら所有国
    /// (親ステートの `owner`) も `owner` (占領地では編成できない)・そこで戦闘が起きていない・
    /// 資源 `>= recruit_cost`。
    pub fn check_recruit(&self, owner: RealmId, province: ProvinceId) -> Result<(), CommandError> {
        self.check_recruit_of(owner, province, UnitTypeId(0))
    }

    /// M4d: [`World::check_recruit`] の部隊の種類つき版 (費用は種類の `recruit_cost`)。
    pub fn check_recruit_of(
        &self,
        owner: RealmId,
        province: ProvinceId,
        unit_type: UnitTypeId,
    ) -> Result<(), CommandError> {
        if !self.resources_enabled() {
            return Err(CommandError::RecruitDisabled);
        }
        self.check_realm(owner)?;
        self.check_province(province)?;
        if self.province(province).and_then(|p| p.controller) != Some(owner) {
            return Err(CommandError::ProvinceNotControlled {
                province,
                realm: owner,
            });
        }
        if !self.scenario.rules.recruit_in_occupied() && self.province_owner(province) != owner {
            return Err(CommandError::ProvinceNotOwned {
                province,
                realm: owner,
            });
        }
        if self.battle_at(province).is_some() {
            return Err(CommandError::BattleInProgress(province));
        }
        self.check_costs(owner, &self.recruit_costs(owner, unit_type))
    }

    // ---- ロード ----

    /// 資源を初期値にする (ロード時。`realms.json` の `stockpile` → `rules.initial_stockpile` → 0)。
    pub(crate) fn init_stockpiles(&mut self) {
        self.has_production = self.province_production.iter().any(|v| !v.is_empty());
        let extra_defaults: Vec<Fixed> =
            self.catalog.resources.iter().skip(1).map(|r| r.initial).collect();
        self.extra_stockpiles = (0..self.realms.len())
            .map(|i| {
                if i == 0 {
                    vec![Fixed::ZERO; extra_defaults.len()]
                } else {
                    extra_defaults
                        .iter()
                        .enumerate()
                        .map(|(k, &d)| {
                            self.initial_extra_stockpiles
                                .get(i)
                                .and_then(|v| v.get(k))
                                .copied()
                                .flatten()
                                .unwrap_or(d)
                        })
                        .collect()
                }
            })
            .collect();
        let default = self.catalog.resources[0].initial;
        self.stockpiles = (0..self.realms.len())
            .map(|i| {
                if i == 0 {
                    Fixed::ZERO
                } else {
                    self.initial_stockpiles
                        .get(i)
                        .copied()
                        .flatten()
                        .unwrap_or(default)
                }
            })
            .collect();
        self.match_outcome = None;
        // 開始時点で脱落している陣営 (陸地も部隊もないデータ) には印だけ付け、イベントは出さない。
        self.eliminated_realms = BTreeSet::new();
        let start: BTreeSet<RealmId> = self
            .realms
            .iter()
            .filter(|r| r.id.0 != 0 && r.parent.is_none() && self.is_realm_eliminated(r.id))
            .map(|r| r.id)
            .collect();
        self.eliminated_realms = start;
    }

    // ---- 日次処理 ----

    /// 1 日ぶんの日次処理: 修正値の期限切れ (M5a) → (M7c-2) 変数の自動変化・数値と条件の評価 → 停戦の明け (M5b) → 講和の提案の期限切れ (M5b Step 2) →
    /// (M6) 同盟の提案の期限切れ・待ち期間の明け・包囲網の維持 → 収入 → 補充 → 脱落 → (M6) 外交の掃除 → 勝敗判定 →
    /// (M7d-1) プロジェクトの進み → NPC AI → `on_monthly` (M5a、月初だけ) → イベント・ディシジョン →
    /// (M7d-1) AI が始めるプロジェクト (モジュール説明と [`crate::ai`] を参照)。
    pub(crate) fn run_daily(&mut self, events: &mut Vec<WorldEvent>) {
        self.expire_modifiers(events);
        // M7c-2: 変数の毎日の自動変化 → 数値の基礎値・条件・強さの評価 (使わないシナリオでは何もしない)。
        self.apply_daily_changes(events);
        self.evaluate_held(events);
        self.expire_truces();
        self.expire_peace_proposals(events);
        // M6: 同盟の提案の期限切れ → 待ち期間の明け → 包囲網の解散・資格の喪失。
        self.expire_alliance_proposals(events);
        self.expire_alliance_cooldowns();
        self.maintain_coalitions(events);
        self.collect_income();
        self.recover_units(1);
        self.update_eliminations(events);
        // M6: 脱落した陣営の同盟・提案・包囲網を黙って外す (外したら取り残された部隊を追放する)。
        if self.prune_diplomacy_state() {
            self.expel_stranded_units(events);
        }
        self.check_victory(events);
        // M7d-1: プロジェクトの進み (その日の数値と占領を使い、空いた枠を AI が同じ日に使えるように、AI の前)。
        self.run_projects(events);
        self.run_ai(events);
        self.run_monthly_on_actions(events);
        self.run_scripted(events);
        // M7d-1: AI が新しく始めるプロジェクト (AI の決定の後)。
        self.run_ai_projects(events);
    }

    fn collect_income(&mut self) {
        if !self.resources_enabled() {
            return;
        }
        let counts = self.controlled_land_counts();
        for ri in 0..self.catalog.resources.len() {
            let resource = ResourceId(ri as u16);
            let r = &self.catalog.resources[ri];
            let produced = self.has_production
                && self
                    .province_production
                    .iter()
                    .any(|v| v.iter().any(|&(id, _)| id == resource));
            let modified = self
                .modifiers
                .affects(crate::modifiers::ModifierKind::ResourceIncome);
            if r.base_daily_income <= Fixed::ZERO
                && r.province_daily_income <= Fixed::ZERO
                && !produced
                && !modified
            {
                continue;
            }
            let max = r.max;
            let places = self.place_income_deltas(resource);
            for (i, &count) in counts.iter().enumerate().skip(1) {
                let realm = RealmId(i as u16);
                let local = places.get(i).map_or(Fixed::ZERO, |&(delta, _)| delta);
                let income = self.income_for(realm, resource, count, local);
                if income <= Fixed::ZERO {
                    continue;
                }
                let have = self.stockpile_of(realm, resource);
                let next = have + income;
                let next = max.map_or(next, |m| next.min(m));
                self.add_stockpile_of(realm, resource, next - have);
            }
        }
    }

    /// 脱落の印を更新する (モジュール説明の 3.)。最上位陣営を `RealmId` 昇順に見る。
    /// 先に降伏・滅亡の処理 (`capitulate`) をし、その後で印を付け直す。降伏で他の陣営の部隊が
    /// 追放・解散されて別の陣営が滅ぶこともあるので、処理する陣営が無くなるまで繰り返す
    /// (各陣営の処理は 1 回で終わり、他陣営の処理で仕事が戻ることはないので、陣営数 + 1 周で止まる)。
    fn update_eliminations(&mut self, events: &mut Vec<WorldEvent>) {
        let tops: Vec<RealmId> = self
            .realms
            .iter()
            .filter(|r| r.id.0 != 0 && r.parent.is_none())
            .map(|r| r.id)
            .collect();
        loop {
            let mut any = false;
            for &side in &tops {
                if !self.has_fallen(side) || !self.capitulation_pending(side) {
                    continue;
                }
                if !self.eliminated_realms.contains(&side) {
                    events.push(WorldEvent::RealmEliminated { realm: side });
                    self.eliminated_realms.insert(side);
                }
                self.capitulate(side, events);
                any = true;
            }
            if !any {
                break;
            }
        }
        let mut marks = BTreeSet::new();
        for side in tops {
            if self.is_realm_eliminated(side) {
                if !self.eliminated_realms.contains(&side) {
                    events.push(WorldEvent::RealmEliminated { realm: side });
                }
                marks.insert(side);
            }
        }
        self.eliminated_realms = marks;
    }

    /// 陣営 (最上位 Realm `side`) が陸地を 1 つも支配していない。
    fn side_has_no_land(&self, side: RealmId) -> bool {
        let tops = self.top_realm_table();
        !self.provinces.iter().any(|p| {
            p.id.0 != 0
                && p.kind == ProvinceKind::Land
                && p.controller.is_some_and(|c| Self::top_of(&tops, c) == side)
        })
    }

    /// 陣営が滅んだか (モジュール説明の 3.): 陸地を 1 つも支配せず、AI の陣営なら部隊が残っていても、
    /// AI でない (プレイヤーの) 陣営なら部隊も 1 つも無いとき。
    pub(crate) fn has_fallen(&self, side: RealmId) -> bool {
        if self.is_ai(side) {
            self.side_has_no_land(side)
        } else {
            self.is_realm_eliminated(side)
        }
    }

    /// 滅んだ陣営にまだ後始末が残っているか: 陣営の Realm が所有し他陣営が支配する陸地・陣営の部隊・
    /// 陣営の戦争のどれかがある。
    fn capitulation_pending(&self, side: RealmId) -> bool {
        let tops = self.top_realm_table();
        let top = |id: RealmId| Self::top_of(&tops, id);
        self.wars.iter().any(|&(a, b)| top(a) == side || top(b) == side)
            || self.units.iter().any(|u| top(u.owner) == side)
            || self.provinces.iter().any(|p| {
                p.id.0 != 0
                    && p.kind == ProvinceKind::Land
                    && p.controller.is_some_and(|c| top(c) != side)
                    && top(self.province_owner(p.id)) == side
            })
    }

    /// 降伏・滅亡の後始末 (モジュール説明の 3.)。イベントは次の順 (それぞれ ID 昇順):
    /// 所有の移る県の `ProvinceOwnerChanged` → 正規化の `StateOwnerChanged` → 陣営の部隊の `UnitDisbanded`
    /// (戦闘から外れて終わる戦闘の `BattleEnded` を含む) → 陣営の戦争ごとの `WarEnded` (白紙。停戦なし) →
    /// 戦闘の整理・取り残された部隊の追放。
    fn capitulate(&mut self, side: RealmId, events: &mut Vec<WorldEvent>) {
        let tops = self.top_realm_table();
        let top = |id: RealmId| Self::top_of(&tops, id);
        // 1. 陣営の Realm (傀儡を含む) が所有し、他陣営が支配している陸地を、その支配者 (直接の Realm) の
        //    所有にする (割譲講和と同じく直接の支配者へ。本来の首都も移す)。
        let transfers: Vec<(ProvinceId, RealmId)> = self
            .provinces
            .iter()
            .filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land)
            .filter_map(|p| {
                let c = p.controller?;
                (top(c) != side && top(self.province_owner(p.id)) == side).then_some((p.id, c))
            })
            .collect();
        for &(p, c) in &transfers {
            self.set_province_owner(p, c, events);
        }
        self.normalize_ownership(events);
        // 2. 陣営の部隊 (傀儡の部隊を含む) を解散する (`UnitId` 昇順)。AI の目標の記憶も消す。
        let disbanded: Vec<UnitId> = self
            .units
            .iter()
            .filter(|u| top(u.owner) == side)
            .map(|u| u.id)
            .collect();
        for &unit in &disbanded {
            events.push(WorldEvent::UnitDisbanded { unit });
            self.remove_from_all_battles(unit, None, events);
            self.ai_orders.remove(&unit);
        }
        if !disbanded.is_empty() {
            self.units.retain(|u| top(u.owner) != side);
            self.lookup_dirty = true;
        }
        // 3. 陣営の戦争をすべて終える (戦争の組の昇順。白紙・停戦なし。開始日と講和の提案も消える)。
        //    1. の後なので、戻す占領は残っていない。
        let wars: Vec<(RealmId, RealmId)> = self
            .wars
            .iter()
            .copied()
            .filter(|&(a, b)| top(a) == side || top(b) == side)
            .collect();
        for key in wars {
            self.end_war(key, PeaceTerms::White, events);
        }
        // 4. 戦闘を整理し、所有が移った県に取り残された (入れなくなった) 他陣営の部隊を追放する。
        //    宗主関係は変えず、ほかの陣営どうしの占領・部隊には触れない (`normalize_occupation` は呼ばない)。
        self.prune_battles(events);
        let moved: BTreeSet<ProvinceId> = transfers.iter().map(|&(p, _)| p).collect();
        self.expel_stranded_units_where(events, |p| moved.contains(&p));
        // 5. (M6) 滅んだ陣営の同盟・提案・包囲網を黙って外す (同盟は引き継がない)。外したら、友軍でなくなった
        //    土地に取り残された部隊を追放する。外交を使わないシナリオでは何もしない。
        if self.prune_diplomacy_state() {
            self.expel_stranded_units(events);
        }
    }

    /// 勝敗判定 (未決着かつ `victory_land_ratio` があるときだけ)。
    fn check_victory(&mut self, events: &mut Vec<WorldEvent>) {
        if self.match_outcome.is_some() {
            return;
        }
        let Some(threshold) = self.scenario.rules.victory_land_ratio else {
            return;
        };
        let total = self.land_province_count();
        let counts = self.side_land_counts();
        let sides: Vec<RealmId> = self
            .realms
            .iter()
            .filter(|r| r.id.0 != 0 && r.parent.is_none())
            .map(|r| r.id)
            .collect();
        let count_of = |r: RealmId| counts.get(usize::from(r.0)).copied().unwrap_or(0);
        // 支配数が最も多い陣営 (同数は RealmId の小さい方)。分母が同じなので支配率の比較と同じ。
        let best = |cands: &mut dyn Iterator<Item = RealmId>| {
            cands.fold(None::<RealmId>, |acc, r| match acc {
                Some(a) if count_of(a) >= count_of(r) => Some(a),
                _ => Some(r),
            })
        };

        let mut decided: Option<(Option<RealmId>, MatchEndReason)> = None;
        if total > 0 {
            let ratio = |r: RealmId| Fixed::ratio(i64::from(count_of(r)), i64::from(total));
            let mut qualifying = sides.iter().copied().filter(|&r| ratio(r) >= threshold);
            if let Some(w) = best(&mut qualifying) {
                decided = Some((Some(w), MatchEndReason::LandControl));
            }
        }
        if decided.is_none() {
            // 脱落していない陣営が 1 つだけ残った (脱落の定義は is_realm_eliminated に一元化)。
            let alive: Vec<RealmId> = sides
                .iter()
                .copied()
                .filter(|&r| !self.is_realm_eliminated(r))
                .collect();
            if let [only] = alive.as_slice() {
                decided = Some((Some(*only), MatchEndReason::Elimination));
            }
        }
        if decided.is_none() {
            if let Some(max_days) = self.scenario.rules.max_days {
                if self.clock.day_index() >= u64::from(max_days) {
                    let w = best(&mut sides.iter().copied());
                    decided = Some((w, MatchEndReason::TimeLimit));
                }
            }
        }
        if let Some((winner, reason)) = decided {
            self.match_outcome = Some(MatchOutcome {
                winner,
                reason,
                tick: self.clock.tick,
            });
            events.push(WorldEvent::MatchEnded { winner, reason });
        }
    }

    // ---- コマンド ----

    /// `RecruitUnit`: 条件は [`World::check_recruit`]。費用を払い、兵力 `recruit_initial_strength` の
    /// ユニットを採番して置く (`UnitRecruited`)。
    pub(crate) fn cmd_recruit_unit(
        &mut self,
        owner: RealmId,
        province: ProvinceId,
        unit_type: Option<&str>,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let ty = self.resolve_unit_type(unit_type)?;
        self.check_recruit_of(owner, province, ty)?;
        let costs = self.recruit_costs(owner, ty);
        let cost = costs[0];
        let strength = self.catalog.unit_type(ty).recruit_initial_strength;
        let unit = self.push_unit_of(owner, province, Some(strength), ty)?;
        for (i, &c) in costs.iter().enumerate() {
            if c > Fixed::ZERO {
                self.add_stockpile_of(owner, ResourceId(i as u16), -c);
            }
        }
        let place = self
            .province(province)
            .map_or_else(|| province.to_string(), |p| format!("{} ({})", p.name, province));
        Ok((
            format!(
                "{} が {} で部隊を編成しました (ユニット {}、兵力 {}、費用 {}、残り {})",
                self.realm_label(owner),
                place,
                unit,
                strength,
                cost,
                self.stockpile(owner)
            ),
            vec![WorldEvent::UnitRecruited {
                unit,
                owner,
                province,
                cost,
            }],
        ))
    }
}

#[cfg(test)]
#[path = "economy_tests.rs"]
mod tests;
