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
//! 3. **脱落** (M4a Step 7): 脱落 = 陣営 (最上位 Realm) が陸地を 1 つも支配せず、陣営のユニットも
//!    1 つもないこと ([`World::is_realm_eliminated`]。判定はこの 1 か所に置き、AI・終局判定・GUI が使う)。
//!    初めて満たした陣営について [`WorldEvent::RealmEliminated`] を 1 回だけ出し、印を
//!    [`World::eliminated_realms`] に残す (`state_hash` と `WorldSave` の対象)。開発者コマンドなどで
//!    陸地か部隊が戻った陣営は印を外す (イベントは出さない)。最上位でなくなった Realm の印も外す。
//! 4. **勝敗判定** (未決着のときだけ): 最上位陣営ごとの陸地の支配率 ([`World::side_land_ratio`])
//!    → 脱落していない陣営が 1 つだけ → `max_days` の順に判定する。決着したら `MatchEnded` を出して [`World::match_outcome`]
//!    に記録し、以後は判定しない (シミュレーションは止めない)。
//! 5. **NPC AI** (未決着のときだけ。M4a Step 4、[`crate::ai`])。
//!
//! 陸プロヴィンスは `ProvinceKind::Land` (`ProvinceId(0)` と通行不可は数えない)。支配は `controller`。

use std::collections::BTreeSet;

use crate::fixed::Fixed;
use crate::types::{
    CommandError, MatchEndReason, MatchOutcome, ProvinceId, ProvinceKind, RealmId, WorldEvent,
};
use crate::world::World;

impl World {
    // ---- 読み取り ----

    /// 資源の仕組みが有効か (モジュール説明を参照)。
    pub fn resources_enabled(&self) -> bool {
        self.scenario.rules.resource_rules_specified()
            || self.initial_stockpiles.iter().any(Option::is_some)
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

    /// Realm の 1 日あたりの収入 (資源の仕組みが無効なら 0。上限による頭打ちは含まない)。
    pub fn daily_income(&self, realm: RealmId) -> Fixed {
        if !self.resources_enabled() || realm.0 == 0 {
            return Fixed::ZERO;
        }
        let count = self
            .controlled_land_counts()
            .get(usize::from(realm.0))
            .copied()
            .unwrap_or(0);
        Self::income_for(&self.scenario.rules, count)
    }

    fn income_for(rules: &crate::scenario::Rules, count: u32) -> Fixed {
        if count == 0 {
            return Fixed::ZERO;
        }
        rules.base_daily_income() + rules.province_daily_income().mul_int(i64::from(count))
    }

    /// `RecruitUnit { owner, province }` が今できるか (状態は変えない。GUI のボタンの可否・理由用)。
    ///
    /// 条件: 資源の仕組みが有効・`owner` が実在 (無所属以外)・`province` が陸地で `controller == Some(owner)`
    /// (直接の支配。宗主の土地では編成できない)・`rules.recruit_in_occupied` が偽 (既定) なら所有国
    /// (親ステートの `owner`) も `owner` (占領地では編成できない)・そこで戦闘が起きていない・
    /// 資源 `>= recruit_cost`。
    pub fn check_recruit(&self, owner: RealmId, province: ProvinceId) -> Result<(), CommandError> {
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
        let need = self.scenario.rules.recruit_cost();
        let have = self.stockpile(owner);
        if have < need {
            return Err(CommandError::InsufficientStockpile {
                realm: owner,
                need,
                have,
            });
        }
        Ok(())
    }

    // ---- ロード ----

    /// 資源を初期値にする (ロード時。`realms.json` の `stockpile` → `rules.initial_stockpile` → 0)。
    pub(crate) fn init_stockpiles(&mut self) {
        let default = self.scenario.rules.initial_stockpile();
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

    /// 1 日ぶんの日次処理: 収入 → 補充 → 脱落 → 勝敗判定 → NPC AI (モジュール説明と [`crate::ai`] を参照)。
    pub(crate) fn run_daily(&mut self, events: &mut Vec<WorldEvent>) {
        self.collect_income();
        self.recover_units(1);
        self.update_eliminations(events);
        self.check_victory(events);
        self.run_ai(events);
    }

    fn collect_income(&mut self) {
        if !self.resources_enabled() {
            return;
        }
        let rules = &self.scenario.rules;
        if rules.base_daily_income() <= Fixed::ZERO && rules.province_daily_income() <= Fixed::ZERO {
            return;
        }
        let max = rules.max_stockpile;
        let counts = self.controlled_land_counts();
        for (i, &count) in counts.iter().enumerate().skip(1) {
            let income = Self::income_for(&self.scenario.rules, count);
            if income <= Fixed::ZERO {
                continue;
            }
            let realm = RealmId(i as u16);
            let next = self.stockpile(realm) + income;
            let next = max.map_or(next, |m| next.min(m));
            let delta = next - self.stockpile(realm);
            self.add_stockpile(realm, delta);
        }
    }

    /// 脱落の印を更新する (モジュール説明の 3.)。最上位陣営を `RealmId` 昇順に見る。
    fn update_eliminations(&mut self, events: &mut Vec<WorldEvent>) {
        let tops: Vec<RealmId> = self
            .realms
            .iter()
            .filter(|r| r.id.0 != 0 && r.parent.is_none())
            .map(|r| r.id)
            .collect();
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
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_recruit(owner, province)?;
        let cost = self.scenario.rules.recruit_cost();
        let strength = self.scenario.rules.recruit_initial_strength();
        let unit = self.push_unit(owner, province, Some(strength))?;
        self.add_stockpile(owner, -cost);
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
