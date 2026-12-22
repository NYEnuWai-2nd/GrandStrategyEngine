//! 戦闘 (M3c)。
//!
//! ## 開始と参加
//!
//! - 移動中のユニットが次の行き先の辺コストに達したとき、行き先に敵対ユニットがいれば、
//!   そのプロヴィンスで戦闘を始める (既にあれば攻撃側として合流する)。攻撃側は自分のプロヴィンスに
//!   留まり `movement` を保持するが、参加中は移動処理で `progress` を加算しない (凍結)。参加時に
//!   `progress` を `min(progress, 辺コスト)` に切り詰める。
//! - 合流できるのは、現在の攻撃側のどのユニットとも戦争中でなく、防御側のいずれかと戦争中のユニットだけ
//!   (三つ巴の禁止)。それ以外は M3b と同じ `UnitMoveBlocked { HostileUnit }` で止める。
//! - 防御側は戦場にいる、攻撃側と戦争中の陣営のユニット。戦闘中に戦場へ入ってきた (移動・配置・退却)
//!   ユニットも、攻撃側のいずれかと戦争中なら防御側に加わる。
//! - 1 ユニットが「ある戦闘の攻撃側」と「自分のいるプロヴィンスの戦闘の防御側」を兼ねることはある。
//!
//! ## 解決 (毎 tick、`BattleId` 昇順)
//!
//! 総兵力 `S_att` / `S_def` から損害 `D_def = S_att × rate × (1 + r_att/1000)`、
//! `D_att = S_def × rate × defender_bonus × (1 + r_def/1000)` を求め、各ユニットの兵力に比例して
//! 配分する (0 方向切り捨て、端数は ID 昇順に 1 raw ずつ)。乱数は解決する戦闘ごとに攻撃側 → 防御側の
//! 順に 1 回ずつ引く (戦況によらず 2 回)。その tick の解決前に終わった戦闘は乱数を引かない。
//! その後、参加ユニットを ID 昇順に見て、兵力 0 以下は壊滅、退却閾値未満は退却させる。
//! 壊滅・退却したユニットは参加中のすべての戦闘から外し、片側が空になった **他の** 戦闘はその場で
//! 終了する。解決中の戦闘は参加ユニットを処理し終えてから終了判定する。

use crate::fixed::{isqrt_ceil_u128, Fixed};
use crate::scenario::Rules;
use crate::types::{
    Battle, BattleId, BattleSide, CommandError, ProvinceId, ProvinceKind, UnitId, WorldEvent,
};
use crate::world::World;

/// 攻め勝つのに要る兵力 (M4a Step 7)。AI の局地攻撃・宣戦の判断と GUI の攻撃予測が同じこの関数を使う。
///
/// 損害は防御側が `S_att × rate`、攻撃側が `S_def × rate × defender_bonus` (乱数の振れ幅を 0 とみなす)。
/// 1 tick ごとに `S_att² − defender_bonus × S_def²` の符号が保たれる (`(1 − bonus × rate²)` 倍になるだけ)
/// ので、退却の閾値が双方とも最大兵力に同じ割合を掛けた値 (満兵力の部隊どうし) なら、攻撃側が勝つのは
/// `S_att > √defender_bonus × S_def` のとき。返すのは `√defender_bonus × defender_strength` の
/// raw 単位の切り上げ (`Fixed` の整数演算だけで求める)。`defender_bonus` 1.5 で約 1.225 倍、2.3 で約 1.517 倍。
///
/// 兵力が損耗した部隊が混ざると退却の閾値が兵力に比例しなくなるので目安になる。乱数の振れ幅
/// (`combat_spread_permille`) があると 1 局ごとの勝敗は境界の前後で揺れる。
pub fn required_attack_strength(defender_strength: Fixed, rules: &Rules) -> Fixed {
    required_attack_strength_with(defender_strength, rules.defender_bonus())
}

/// [`required_attack_strength`] の防御補正を直接渡す版 (M4d)。地形と部隊の種類を含めるときは
/// 実効の防御補正 [`crate::catalog::effective_bonus`] (= 地形の `defender_bonus × 防御側の平均 defense ÷
/// 攻撃側の平均 attack`) を渡す。攻撃側の損害が `S_def × rate × bonus × d̄`、防御側の損害が
/// `S_att × rate × ā` なら `ā × S_att² − bonus × d̄ × S_def²` の符号が保たれるので、境界は
/// `S_att = √(bonus × d̄ ÷ ā) × S_def`。
pub fn required_attack_strength_with(defender_strength: Fixed, bonus: Fixed) -> Fixed {
    if defender_strength <= Fixed::ZERO {
        return Fixed::ZERO;
    }
    let d = defender_strength.raw() as u128;
    let b = bonus.raw().max(0) as u128;
    // raw(√b × D) = √(D_raw² × b_raw / 1000)。D_raw² × b_raw は u128 に収まる範囲で計算し、
    // あふれる大きさなら D × √b (切り捨ての √b を使う近似) に落とす。
    match d.checked_mul(d).and_then(|dd| dd.checked_mul(b)) {
        Some(n) => {
            let scaled = n.div_ceil(Fixed::SCALE as u128);
            Fixed::from_milli(i64::try_from(isqrt_ceil_u128(scaled)).unwrap_or(i64::MAX))
        }
        None => defender_strength * bonus.checked_sqrt().unwrap_or(Fixed::ONE),
    }
}

/// 攻撃予測の判定 (M4a Step 7。GUI の攻撃予測が使う)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AttackOutlook {
    /// 必要兵力以上 (乱数の振れ幅を 0 とみなせば勝つ)。
    Favorable,
    /// 必要兵力に届かないが、その 1/1.2 以上 (乱数しだい)。
    Close,
    /// それ未満。
    Unfavorable,
}

/// `attacker` の兵力で `defender` の兵力を攻めたときの見通し ([`required_attack_strength`] と比べる)。
pub fn attack_outlook(attacker: Fixed, defender: Fixed, rules: &Rules) -> AttackOutlook {
    attack_outlook_with(attacker, defender, rules.defender_bonus())
}

/// [`attack_outlook`] の防御補正を直接渡す版 (M4d。[`required_attack_strength_with`] と比べる)。
pub fn attack_outlook_with(attacker: Fixed, defender: Fixed, bonus: Fixed) -> AttackOutlook {
    let need = required_attack_strength_with(defender, bonus);
    if attacker >= need {
        AttackOutlook::Favorable
    } else if attacker * Fixed::from_milli(1200) >= need {
        AttackOutlook::Close
    } else {
        AttackOutlook::Unfavorable
    }
}

/// 昇順 Vec への挿入 (重複は入れない)。
fn insert_sorted(list: &mut Vec<UnitId>, id: UnitId) -> bool {
    match list.binary_search(&id) {
        Ok(_) => false,
        Err(pos) => {
            list.insert(pos, id);
            true
        }
    }
}

fn remove_sorted(list: &mut Vec<UnitId>, id: UnitId) -> bool {
    match list.binary_search(&id) {
        Ok(pos) => {
            list.remove(pos);
            true
        }
        Err(_) => false,
    }
}

impl World {
    // ---- 読み取り ----

    pub(crate) fn battle_index(&self, id: BattleId) -> Option<usize> {
        self.battles.binary_search_by_key(&id, |b| b.id).ok()
    }

    /// ID で戦闘を引く。
    pub fn battle(&self, id: BattleId) -> Option<&Battle> {
        self.battle_index(id).map(|i| &self.battles[i])
    }

    /// `unit` が攻撃側として参加している戦闘 (移動先は 1 つなので高々 1 つ)。
    pub fn attacking_battle(&self, unit: UnitId) -> Option<&Battle> {
        self.battles
            .iter()
            .find(|b| b.attackers.binary_search(&unit).is_ok())
    }

    /// `unit` が防御側として参加している戦闘 (所在地の戦闘なので高々 1 つ)。
    pub fn defending_battle(&self, unit: UnitId) -> Option<&Battle> {
        self.battles
            .iter()
            .find(|b| b.defenders.binary_search(&unit).is_ok())
    }

    /// `unit` がいずれかの戦闘に参加しているか。
    pub fn in_battle(&self, unit: UnitId) -> bool {
        self.battles.iter().any(|b| {
            b.attackers.binary_search(&unit).is_ok() || b.defenders.binary_search(&unit).is_ok()
        })
    }

    fn strength_of(&self, unit: UnitId) -> Fixed {
        self.unit(unit).map_or(Fixed::ZERO, |u| u.strength)
    }

    /// M4d: プロヴィンスの防御補正 (地形の `defender_bonus`。地形が無ければ `rules.defender_bonus`)。
    pub fn province_defender_bonus(&self, province: ProvinceId) -> Fixed {
        self.province_terrain
            .get(usize::from(province.0))
            .copied()
            .flatten()
            .and_then(|t| self.catalog.terrain(t))
            .map_or_else(|| self.scenario.rules.defender_bonus(), |t| t.defender_bonus)
    }

    /// M4d: プロヴィンスの地形 (無ければ `None`)。
    pub fn province_terrain(&self, province: ProvinceId) -> Option<&crate::catalog::Terrain> {
        self.province_terrain
            .get(usize::from(province.0))
            .copied()
            .flatten()
            .and_then(|t| self.catalog.terrain(t))
    }

    /// 部隊の攻撃か防御の倍率 (種類の値に所有者の修正値 `unit_attack` / `unit_defense` を合成。M5a)。
    fn unit_combat_value(&self, u: &crate::types::Unit, defense: bool) -> Fixed {
        if defense {
            self.unit_defense_value(u)
        } else {
            self.unit_attack_value(u)
        }
    }

    /// M4d: ユニットの集まりの兵力加重の平均倍率 (`attack` か `defense`。空・兵力 0 なら 1)。
    /// M5a: 所有者の修正値 `unit_attack` / `unit_defense` を合成した値で平均する。
    pub fn mean_multiplier(&self, units: &[UnitId], defense: bool) -> Fixed {
        let mut total = Fixed::ZERO;
        let mut weighted = Fixed::ZERO;
        for &id in units {
            let Some(u) = self.unit(id) else { continue };
            total += u.strength;
            weighted += u.strength * self.unit_combat_value(u, defense);
        }
        if total <= Fixed::ZERO {
            return Fixed::ONE;
        }
        weighted.checked_div(total).unwrap_or(Fixed::ONE)
    }

    /// M4d: `attackers` が `province` の `defenders` を攻めるときの実効の防御補正
    /// ([`crate::catalog::effective_bonus`]。[`required_attack_strength_with`] に渡す)。
    pub fn attack_bonus(&self, province: ProvinceId, attackers: &[UnitId], defenders: &[UnitId]) -> Fixed {
        let terrain = self.province_defender_bonus(province);
        if self.combat_uniform() {
            return terrain;
        }
        // M7c-2: 守る部隊がまだいない県 (隣から駆けつける兵力を見込む) では、県の修正値だけを見る。
        let defense = if defenders.is_empty() {
            self.place_defense_factor(province)
        } else {
            self.mean_multiplier(defenders, true)
        };
        crate::catalog::effective_bonus(
            terrain,
            defense,
            self.mean_multiplier(attackers, false),
        )
        .unwrap_or(Fixed::MAX)
    }

    /// 兵力 × 倍率の合計 (`attack` か `defense`。M5a の修正値を合成した倍率)。
    fn power_of(&self, list: &[UnitId], defense: bool) -> Fixed {
        list.iter()
            .filter_map(|&id| self.unit(id))
            .map(|u| u.strength * self.unit_combat_value(u, defense))
            .sum()
    }

    /// `unit` の所有者と `others` のいずれかが戦争中か。
    fn at_war_with_any(&self, owner: crate::types::RealmId, others: &[UnitId]) -> bool {
        others
            .iter()
            .any(|&o| self.unit(o).is_some_and(|u| self.at_war(u.owner, owner)))
    }

    // ---- 開始・参加・離脱 ----

    /// 移動処理から: `units[idx]` が `target` (辺コスト `cost`) へ入ろうとして敵対ユニットがいたとき。
    /// 戦闘を始めるか合流して `true`。合流できない (三つ巴・採番切れ) なら `false` (呼び出し側が止める)。
    pub(crate) fn engage(
        &mut self,
        idx: usize,
        target: ProvinceId,
        cost: Fixed,
        events: &mut Vec<WorldEvent>,
    ) -> bool {
        let (id, owner) = (self.units[idx].id, self.units[idx].owner);
        if let Some(bi) = self.battles.iter().position(|b| b.province == target) {
            let b = &self.battles[bi];
            if self.at_war_with_any(owner, &b.attackers)
                || !self.at_war_with_any(owner, &b.defenders)
            {
                return false;
            }
            let battle = b.id;
            insert_sorted(&mut self.battles[bi].attackers, id);
            events.push(WorldEvent::UnitJoinedBattle {
                battle,
                unit: id,
                side: BattleSide::Attacker,
            });
        } else {
            let defenders: Vec<UnitId> = self
                .units_at(target)
                .filter(|u| self.at_war(u.owner, owner))
                .map(|u| u.id)
                .collect();
            if defenders.is_empty() {
                return false;
            }
            let Some(next) = self.next_battle_id.checked_add(1) else {
                return false;
            };
            let battle = BattleId(self.next_battle_id);
            self.next_battle_id = next;
            // 採番は単調増加なので末尾に足すだけで ID 昇順が保たれる。
            self.battles.push(Battle {
                id: battle,
                province: target,
                attackers: vec![id],
                defenders: defenders.clone(),
                start_tick: self.clock.tick,
            });
            events.push(WorldEvent::BattleStarted {
                battle,
                province: target,
            });
            events.push(WorldEvent::UnitJoinedBattle {
                battle,
                unit: id,
                side: BattleSide::Attacker,
            });
            for d in defenders {
                events.push(WorldEvent::UnitJoinedBattle {
                    battle,
                    unit: d,
                    side: BattleSide::Defender,
                });
            }
        }
        if let Some(mv) = self.units[idx].movement.as_mut() {
            mv.progress = mv.progress.min(cost);
        }
        true
    }

    /// `unit` が今いるプロヴィンスで戦闘中なら、攻撃側のいずれかと戦争中のとき防御側に加える
    /// (戦場へ入ってきた・配置された・退却してきたユニット)。
    pub(crate) fn join_defender_on_arrival(&mut self, unit: UnitId, events: &mut Vec<WorldEvent>) {
        let Some(u) = self.unit(unit) else {
            return;
        };
        let (owner, location) = (u.owner, u.location);
        let Some(bi) = self.battles.iter().position(|b| b.province == location) else {
            return;
        };
        if !self.at_war_with_any(owner, &self.battles[bi].attackers) {
            return;
        }
        if insert_sorted(&mut self.battles[bi].defenders, unit) {
            events.push(WorldEvent::UnitJoinedBattle {
                battle: self.battles[bi].id,
                unit,
                side: BattleSide::Defender,
            });
        }
    }

    /// 防御側の `unit` が戦場 `from` を離れた (移動処理から)。防御側が空になれば攻撃側の勝ち。
    pub(crate) fn leave_defending(
        &mut self,
        unit: UnitId,
        from: ProvinceId,
        events: &mut Vec<WorldEvent>,
    ) {
        let Some(bi) = self.battles.iter().position(|b| b.province == from) else {
            return;
        };
        if remove_sorted(&mut self.battles[bi].defenders, unit) {
            events.push(WorldEvent::UnitLeftBattle {
                battle: self.battles[bi].id,
                unit,
            });
            self.end_battle_if_decided(bi, events);
        }
    }

    /// 攻撃側の `unit` が命令 (`StopUnit` / 別の行き先への `MoveUnit`) で戦闘から抜ける。
    /// 攻撃側が空になれば防御側の勝ち。
    pub(crate) fn leave_attacking(&mut self, unit: UnitId, events: &mut Vec<WorldEvent>) {
        let Some(bi) = self
            .battles
            .iter()
            .position(|b| b.attackers.binary_search(&unit).is_ok())
        else {
            return;
        };
        remove_sorted(&mut self.battles[bi].attackers, unit);
        events.push(WorldEvent::UnitLeftBattle {
            battle: self.battles[bi].id,
            unit,
        });
        self.end_battle_if_decided(bi, events);
    }

    /// `unit` を参加中のすべての戦闘から外す (壊滅・退却・解散。`UnitLeftBattle` は出さない)。
    /// 片側が空になった戦闘は、`except` (解決中の戦闘) を除きその場で終了する。
    pub(crate) fn remove_from_all_battles(
        &mut self,
        unit: UnitId,
        except: Option<BattleId>,
        events: &mut Vec<WorldEvent>,
    ) {
        let mut bi = 0;
        while bi < self.battles.len() {
            let b = &mut self.battles[bi];
            let removed = remove_sorted(&mut b.attackers, unit) | remove_sorted(&mut b.defenders, unit);
            if removed && Some(b.id) != except && self.end_battle_if_decided(bi, events) {
                continue; // bi の位置に次の戦闘が詰まった
            }
            bi += 1;
        }
    }

    /// 片側が空なら勝者を決めて終了する。終了したら `true`。
    fn end_battle_if_decided(&mut self, bi: usize, events: &mut Vec<WorldEvent>) -> bool {
        let b = &self.battles[bi];
        let winner = match (b.attackers.is_empty(), b.defenders.is_empty()) {
            (false, false) => return false,
            (false, true) => Some(BattleSide::Attacker),
            (true, false) => Some(BattleSide::Defender),
            (true, true) => None,
        };
        self.end_battle(bi, winner, events);
        true
    }

    fn end_battle(&mut self, bi: usize, winner: Option<BattleSide>, events: &mut Vec<WorldEvent>) {
        let b = self.battles.remove(bi);
        events.push(WorldEvent::BattleEnded {
            battle: b.id,
            province: b.province,
            winner,
        });
    }

    /// 戦争状態・陣営・移動の変化の後で、戦闘の参加条件を満たさなくなったユニットを外す
    /// (講和・`SetParent`・`Annex`・移動の取り消しの後に呼ぶ)。
    ///
    /// 攻撃側: 存在し、移動の次の行き先が戦場で、防御側のいずれかと戦争中。
    /// 防御側: 存在し、戦場にいて、(残った) 攻撃側のいずれかと戦争中。
    /// どちらかが空になる戦闘は損害なしで `BattleEnded { winner: None }`。そうでなければ外れたユニットごとに
    /// `UnitLeftBattle`。
    pub(crate) fn prune_battles(&mut self, events: &mut Vec<WorldEvent>) {
        let mut bi = 0;
        while bi < self.battles.len() {
            let b = &self.battles[bi];
            let province = b.province;
            let attackers: Vec<UnitId> = b
                .attackers
                .iter()
                .copied()
                .filter(|&a| {
                    self.unit(a).is_some_and(|u| {
                        u.movement.as_ref().and_then(|m| m.path.first()) == Some(&province)
                            && self.at_war_with_any(u.owner, &b.defenders)
                    })
                })
                .collect();
            let defenders: Vec<UnitId> = b
                .defenders
                .iter()
                .copied()
                .filter(|&d| {
                    self.unit(d).is_some_and(|u| {
                        u.location == province && self.at_war_with_any(u.owner, &attackers)
                    })
                })
                .collect();
            if attackers.is_empty() || defenders.is_empty() {
                self.end_battle(bi, None, events);
                continue;
            }
            let battle = b.id;
            let left: Vec<UnitId> = b
                .attackers
                .iter()
                .chain(b.defenders.iter())
                .copied()
                .filter(|u| attackers.binary_search(u).is_err() && defenders.binary_search(u).is_err())
                .collect();
            let mut left = left;
            left.sort_unstable();
            for unit in left {
                if self.unit(unit).is_some() {
                    events.push(WorldEvent::UnitLeftBattle { battle, unit });
                }
            }
            self.battles[bi].attackers = attackers;
            self.battles[bi].defenders = defenders;
            bi += 1;
        }
    }

    // ---- tick 処理 ----

    /// (2) 戦闘の解決 (`BattleId` 昇順)。
    pub(crate) fn resolve_battles(&mut self, events: &mut Vec<WorldEvent>) {
        if self.battles.is_empty() {
            return;
        }
        let rules = &self.scenario.rules;
        let rate = rules.combat_damage_rate();
        let spread = i64::from(rules.combat_spread_permille());
        let threshold = rules.retreat_threshold();

        let ids: Vec<BattleId> = self.battles.iter().map(|b| b.id).collect();
        for id in ids {
            // この tick の他の戦闘の退却・壊滅で既に終わっていれば解決しない (乱数も引かない)。
            let Some(bi) = self.battle_index(id) else {
                continue;
            };
            let province = self.battles[bi].province;
            let attackers = self.battles[bi].attackers.clone();
            let defenders = self.battles[bi].defenders.clone();
            let total = |w: &World, list: &[UnitId]| -> Fixed {
                list.iter().map(|&u| w.strength_of(u)).sum()
            };
            let s_att = total(self, &attackers);
            let s_def = total(self, &defenders);

            let r_att = self.rng_mut().range_inclusive(-spread, spread);
            let r_def = self.rng_mut().range_inclusive(-spread, spread);
            let bonus = self.province_defender_bonus(province);
            let p_att = self.power_of(&attackers, false);
            let p_def = self.power_of(&defenders, true);
            let d_def = p_att * rate * Fixed::from_milli(1000 + r_att);
            let d_att = p_def * rate * bonus * Fixed::from_milli(1000 + r_def);
            self.distribute_damage(&attackers, s_att, d_att);
            self.distribute_damage(&defenders, s_def, d_def);

            // 参加ユニットを ID 昇順に、壊滅 → 退却の判定。
            let mut participants: Vec<(UnitId, BattleSide)> = attackers
                .iter()
                .map(|&u| (u, BattleSide::Attacker))
                .chain(defenders.iter().map(|&u| (u, BattleSide::Defender)))
                .collect();
            participants.sort_unstable_by_key(|&(u, _)| u);
            for (unit, side) in participants {
                let Some(ui) = self.unit_index(unit) else {
                    continue;
                };
                let strength = self.units[ui].strength;
                let retreat_below =
                    self.catalog.unit_type(self.units[ui].unit_type).max_strength * threshold;
                if strength <= Fixed::ZERO {
                    self.destroy_unit(unit, id, events);
                } else if strength < retreat_below {
                    match side {
                        BattleSide::Attacker => {
                            let at = self.units[ui].location;
                            self.units[ui].movement = None;
                            events.push(WorldEvent::UnitRetreated {
                                unit,
                                from: province,
                                to: at,
                            });
                            self.remove_from_all_battles(unit, Some(id), events);
                        }
                        BattleSide::Defender => match self.retreat_target(unit, province) {
                            Some(to) => {
                                events.push(WorldEvent::UnitRetreated {
                                    unit,
                                    from: province,
                                    to,
                                });
                                self.remove_from_all_battles(unit, Some(id), events);
                                if let Some(ui) = self.unit_index(unit) {
                                    self.units[ui].location = to;
                                    self.units[ui].movement = None;
                                }
                                self.join_defender_on_arrival(unit, events);
                            }
                            None => self.destroy_unit(unit, id, events),
                        },
                    }
                }
            }
            if let Some(bi) = self.battle_index(id) {
                self.end_battle_if_decided(bi, events);
            }
        }
    }

    /// `damage` を `units` (ID 昇順) の兵力に比例して配分する (0 方向切り捨て。端数 `rem` raw は
    /// ID 昇順に 1 raw ずつ `rem` 個のユニットへ)。`total` は `units` の兵力の合計。
    fn distribute_damage(&mut self, units: &[UnitId], total: Fixed, damage: Fixed) {
        if units.is_empty() || total <= Fixed::ZERO || damage <= Fixed::ZERO {
            return;
        }
        let shares: Vec<i64> = units
            .iter()
            .map(|&u| {
                let s = i128::from(self.strength_of(u).raw());
                let share = i128::from(damage.raw()) * s / i128::from(total.raw());
                i64::try_from(share).unwrap_or(i64::MAX)
            })
            .collect();
        let assigned = shares.iter().fold(0i64, |acc, &s| acc.saturating_add(s));
        // 各ユニットの切り捨ては 1 raw 未満なので、rem は必ずユニット数未満。
        let rem = usize::try_from(damage.raw().saturating_sub(assigned)).unwrap_or(0);
        for (k, (&u, share)) in units.iter().zip(shares).enumerate() {
            let extra = i64::from(k < rem);
            if let Some(ui) = self.unit_index(u) {
                self.units[ui].strength -= Fixed::from_milli(share.saturating_add(extra));
            }
        }
    }

    /// 防御側の退却先: 戦場の隣接プロヴィンスのうち、自陣営か友軍 (M6 の同盟国など。[`World::is_friendly`]) が
    /// 支配していて敵対ユニットのいない陸プロヴィンス (`ProvinceId` 昇順の最初)。
    fn retreat_target(&self, unit: UnitId, battlefield: ProvinceId) -> Option<ProvinceId> {
        let owner = self.unit(unit)?.owner;
        self.adjacency
            .neighbors(battlefield)
            .iter()
            .map(|e| e.to)
            .find(|&q| {
                q != battlefield
                    && self.province(q).is_some_and(|p| {
                        p.kind == ProvinceKind::Land
                            && p.controller.is_some_and(|c| self.is_friendly(c, owner))
                    })
                    && !self.has_hostile_unit(owner, q)
            })
    }

    /// 戦闘での壊滅: `UnitDestroyed` を出し、すべての戦闘から外してユニットを削除する。
    fn destroy_unit(&mut self, unit: UnitId, battle: BattleId, events: &mut Vec<WorldEvent>) {
        events.push(WorldEvent::UnitDestroyed { unit, battle });
        self.remove_from_all_battles(unit, Some(battle), events);
        if let Some(ui) = self.unit_index(unit) {
            self.units.remove(ui);
        }
    }

    /// (4) 兵力の回復 (補充): 戦闘に参加しておらず、自陣営か友軍 (M6。[`World::is_friendly`]) が支配する
    /// プロヴィンスにいるユニットの兵力を
    /// `recovery_per_day × days` だけ回復する (上限 `unit_max_strength`)。イベントは出さない。
    /// M5a: 1 日の回復量は所有者の `reinforce_rate` を合成した値 ([`World::reinforce_rate`])。
    ///
    /// M4a: `rules.reinforce_cost_per_strength > 0` なら、回復量 × コストを **所有国** (直接の owner) の
    /// 資源から払う。足りないときは `UnitId` 昇順の先着順に払える分だけ回復させる: 払いきれなかった
    /// 最初のユニットは払える量まで部分回復し、それ以降のその所有国のユニットは回復しない。
    /// 費用は `回復量 × コスト` (`Fixed` の乗算、0 方向切り捨て)。
    pub(crate) fn recover_units(&mut self, days: u64) {
        let rules = &self.scenario.rules;
        let days_i = i64::try_from(days).unwrap_or(i64::MAX);
        let amount = rules.recovery_per_day().mul_int(days_i);
        // M5a: `reinforce_rate` の修正値があれば所有者ごとに合成する。
        let modified = self
            .modifiers
            .affects(crate::modifiers::ModifierKind::ReinforceRate);
        if amount <= Fixed::ZERO && !modified {
            return;
        }
        let paid = self
            .catalog
            .unit_types
            .iter()
            .any(|t| t.reinforce_cost.iter().any(|&c| c > Fixed::ZERO));
        let mut fighting: Vec<UnitId> = self
            .battles
            .iter()
            .flat_map(|b| b.attackers.iter().chain(b.defenders.iter()).copied())
            .collect();
        fighting.sort_unstable();
        // 資源が尽きた (払いきれないユニットが出た) 所有国。`index == RealmId.0`。
        let mut exhausted = vec![false; if paid { self.realms.len() } else { 0 }];
        for i in 0..self.units.len() {
            let u = &self.units[i];
            let ty = self.catalog.unit_type(u.unit_type);
            let max = ty.max_strength;
            if u.strength >= max || fighting.binary_search(&u.id).is_ok() {
                continue;
            }
            let own = self
                .province(u.location)
                .and_then(|p| p.controller)
                .is_some_and(|c| self.is_friendly(c, u.owner));
            if !own {
                continue;
            }
            let amount = if modified {
                self.reinforce_rate(u.owner).mul_int(days_i)
            } else {
                amount
            };
            if amount <= Fixed::ZERO {
                continue;
            }
            let need = amount.min(max - u.strength);
            let owner = u.owner;
            let gain = if paid {
                let oi = usize::from(owner.0);
                if exhausted.get(oi).copied().unwrap_or(true) {
                    continue;
                }
                let costs = self.catalog.unit_type(self.units[i].unit_type).reinforce_cost.clone();
                // 払える回復量 = 資源ごとの `保有 ÷ 費用` の最小 (費用 0 の資源は制約しない)。
                let mut afford = need;
                let mut short = false;
                for (ri, &c) in costs.iter().enumerate() {
                    if c <= Fixed::ZERO {
                        continue;
                    }
                    let have = self.stockpile_of(owner, crate::catalog::ResourceId(ri as u16));
                    if have < need * c {
                        short = true;
                        afford = afford.min(have.checked_div(c).unwrap_or(Fixed::ZERO));
                    }
                }
                let gain = if short {
                    exhausted[oi] = true;
                    afford
                } else {
                    need
                };
                for (ri, &c) in costs.iter().enumerate() {
                    if c > Fixed::ZERO {
                        self.add_stockpile_of(owner, crate::catalog::ResourceId(ri as u16), -(gain * c));
                    }
                }
                gain
            } else {
                need
            };
            if gain > Fixed::ZERO {
                self.units[i].strength += gain;
            }
        }
    }

    // ---- コマンド ----

    /// `SetStrength` (デバッグ用): `0 < value <= unit_max_strength`。退却・壊滅の判定は次の戦闘解決で行う。
    pub(crate) fn cmd_set_strength(
        &mut self,
        unit: UnitId,
        value: Fixed,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let idx = self
            .unit_index(unit)
            .ok_or(CommandError::UnknownUnit(unit))?;
        let max = self.catalog.unit_type(self.units[idx].unit_type).max_strength;
        if value <= Fixed::ZERO || value > max {
            return Err(CommandError::InvalidStrength { value, max });
        }
        let old = self.units[idx].strength;
        self.units[idx].strength = value;
        Ok((
            format!("ユニット {unit} の兵力を {old} → {value} に変更しました"),
            Vec::new(),
        ))
    }
}

#[cfg(test)]
#[path = "combat_tests.rs"]
mod tests;
