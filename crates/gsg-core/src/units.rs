//! ユニット・戦争状態・移動・占領 (M3b)。戦闘は `combat.rs` (M3c)。
//!
//! - ユニットの追加・解散・移動命令・停止と、宣戦・講和は [`SimCommand`](crate::SimCommand) から
//!   (`command.rs` が検証後にここの関数を呼ぶ)。
//! - 移動の進行と占領は [`World::step`] の中で `UnitId` 昇順に 1 体ずつ処理する。
//!
//! ## tick 処理の順序と性質
//!
//! 1. 時計を進める (日・月イベント)。
//! 2. 戦闘を解決する (`combat.rs`)。
//! 3. ユニットを **`UnitId` 昇順** に処理する (戦闘の攻撃側は飛ばす)。移動中なら
//!    `progress += rules.unit_speed`。現在地→次の行き先の辺コストに達したら、その時点で進入可否
//!    ([`World::can_enter`]) と敵対ユニットの有無を再判定し、入れれば 1 プロヴィンス進む
//!    (余りの進捗は持ち越す)。**1 tick に進めるのは最大 1 プロヴィンス**。進入不可なら移動を中止し、
//!    敵対ユニットがいれば戦闘を始める (合流できなければ中止)。進んだユニットについて、その場で
//!    占領判定をする (解放 / 占領)。
//! 4. 日付が変わった tick なら日次処理: 収入 → 兵力の回復 (補充。`combat.rs`) → 勝敗判定
//!    (`economy.rs`)。
//!
//! 同じ tick の中では ID の小さいユニットが先に動き、その結果 (占領・位置) を ID の大きい
//! ユニットの判定が見る。例えば敵どうしが同じプロヴィンスへ同じ tick に入ろうとすると、
//! ID の小さい方が入り、大きい方はそこへ攻撃をかける (戦闘になる)。
//!
//! ## 戦争終了処理 (講和・自動終了で共通)
//!
//! 当事者の陣営 (最上位 Realm とその配下) どうしの占領を所有国へ戻し、相手陣営の領内にいる
//! ユニットの移動を `UnitMoveCancelled { reason: WarEnded }` で取り消す。陣営は宗主・所有を
//! 変える **前** の状態で判定する (`SetParent` / `Annex` は先にこの処理をしてから付け替える)。
//!
//! ## 占領の正規化
//!
//! 「占領は戦争中の陣営間にだけ存在する」を保つため、`SetParent` / `Annex` / `MakePeace` の後に
//! [`World::normalize_occupation`] が、戦争中でない陣営による占領を所有国へ戻す。デバッグ・
//! シナリオ用の `SetController` / `SetOwner` では呼ばない (手動で作った占領は残る)。

use crate::fixed::Fixed;
use crate::pathfind::Pathfinder;
use crate::types::{
    CommandError, MoveBlockReason, MoveCancelReason, Movement, ProvinceId, ProvinceKind, RealmId,
    Unit, UnitId, WorldEvent,
};
use crate::catalog::UnitTypeId;
use crate::cession::PeaceTerms;
use crate::world::World;

impl World {
    // ---- 読み取り (表示用) ----

    /// 移動中のユニットが目的地に着くまでの残り tick 数の見込み (UI 表示用、状態は変えない)。
    ///
    /// 経路上で妨げられない (進入不可・敵対ユニットが無い) と仮定し、[`World::step`] と同じ
    /// 規則 (毎 tick `unit_speed` を加算、辺コストに達したら 1 プロヴィンス進み余りを持ち越す、
    /// 1 tick 最大 1 プロヴィンス) で数える。移動していない・経路上の辺が無いときは `None`。
    pub fn unit_eta_ticks(&self, id: UnitId) -> Option<u64> {
        let unit = self.unit(id)?;
        let mv = unit.movement.as_ref()?;
        let speed = self.unit_speed_value(unit).raw();
        if speed <= 0 {
            return None;
        }
        let mut progress = mv.progress.raw();
        let mut from = unit.location;
        let mut total: u64 = 0;
        for &next in &mv.path {
            let edges = self.adjacency.neighbors(from);
            let k = edges.binary_search_by_key(&next, |e| e.to).ok()?;
            let cost = Fixed::from_int(i64::from(edges[k].cost)).raw();
            let need = cost - progress;
            // 毎 tick 加算後に判定するので、既に足りていても 1 tick はかかる。
            let ticks = if need <= 0 {
                1
            } else {
                (need + speed - 1) / speed
            }
            .max(1);
            progress = progress + ticks * speed - cost;
            total = total.saturating_add(u64::try_from(ticks).ok()?);
            from = next;
        }
        Some(total)
    }

    // ---- tick 処理 ----

    /// (3) 1 tick 分のユニット移動と占領 (`UnitId` 昇順)。
    ///
    /// 戦闘の攻撃側として参加中のユニットは移動ステップ自体を飛ばす (進捗の凍結)。次の行き先に
    /// 敵対ユニットがいれば戦闘を始めるか合流し ([`World::engage`])、合流できなければ
    /// `UnitMoveBlocked { HostileUnit }` で止める。
    pub(crate) fn process_units(&mut self, events: &mut Vec<WorldEvent>) {
        for i in 0..self.units.len() {
            if self.units[i].movement.is_none() {
                continue;
            }
            let id = self.units[i].id;
            if !self.battles.is_empty() && self.attacking_battle(id).is_some() {
                continue;
            }
            let speed = self.unit_speed_value(&self.units[i]);
            let unit = &mut self.units[i];
            let Some(mv) = unit.movement.as_mut() else {
                continue;
            };
            mv.progress += speed;
            let (owner, from, next, progress) = (unit.owner, unit.location, mv.path[0], mv.progress);

            let cost = self
                .adjacency
                .neighbors(from)
                .binary_search_by_key(&next, |e| e.to)
                .ok()
                .map(|k| self.adjacency.neighbors(from)[k].cost);
            if let Some(cost) = cost {
                if progress < Fixed::from_int(i64::from(cost)) {
                    continue;
                }
            }

            let blocked = if cost.is_none() || !self.can_enter(owner, next) {
                Some(MoveBlockReason::CannotEnter)
            } else if self.has_hostile_unit(owner, next) {
                let edge = Fixed::from_int(i64::from(cost.unwrap_or(0)));
                if self.engage(i, next, edge, events) {
                    continue;
                }
                Some(MoveBlockReason::HostileUnit)
            } else {
                None
            };
            if let Some(reason) = blocked {
                self.units[i].movement = None;
                events.push(WorldEvent::UnitMoveBlocked {
                    unit: id,
                    at: from,
                    next,
                    reason,
                });
                continue;
            }

            let cost = Fixed::from_int(i64::from(cost.unwrap_or(0)));
            let unit = &mut self.units[i];
            unit.location = next;
            let arrived = match unit.movement.as_mut() {
                Some(mv) => {
                    mv.progress -= cost;
                    mv.path.remove(0);
                    mv.path.is_empty()
                }
                None => true,
            };
            if arrived {
                unit.movement = None;
            }
            events.push(WorldEvent::UnitMoved {
                unit: id,
                from,
                to: next,
            });
            if !self.battles.is_empty() {
                // 防御側として戦場を離れたら戦闘から抜ける。
                self.leave_defending(id, from, events);
            }
            self.occupy(owner, next, events);
            if !self.battles.is_empty() {
                self.join_defender_on_arrival(id, events);
            }
            if arrived {
                events.push(WorldEvent::UnitArrived { unit: id, at: next });
            }
        }
    }

    /// `owner` のユニットが `p` に入った直後の占領判定。
    ///
    /// `p` の controller が `owner` と戦争中なら、所有国が `owner` の友軍 ([`World::is_friendly`]: 同じ陣営・
    /// M6 の同盟国・同じ標的と戦っている包囲網の仲間) なら所有国へ戻し (解放)、そうでなければ `owner` が占領する。
    fn occupy(&mut self, owner: RealmId, p: ProvinceId, events: &mut Vec<WorldEvent>) {
        let Some(old) = self.province(p).and_then(|prov| prov.controller) else {
            return;
        };
        if !self.at_war(owner, old) {
            return;
        }
        let prov_owner = self.province_owner(p);
        let new = if self.is_friendly(prov_owner, owner) {
            prov_owner
        } else {
            owner
        };
        if new != old {
            self.provinces[usize::from(p.0)].controller = Some(new);
            self.lookup_dirty = true;
            events.push(WorldEvent::ProvinceControllerChanged {
                province: p,
                old_controller: old,
                new_controller: new,
            });
        }
    }

    // ---- コマンド ----

    fn check_unit(&self, id: UnitId) -> Result<usize, CommandError> {
        self.unit_index(id).ok_or(CommandError::UnknownUnit(id))
    }

    fn unit_label(&self, id: UnitId) -> String {
        match self.unit(id) {
            Some(u) => format!("ユニット {} ({})", id, self.realm_label(u.owner)),
            None => format!("ユニット {id}"),
        }
    }

    fn province_label(&self, id: ProvinceId) -> String {
        self.province(id)
            .map_or_else(|| id.to_string(), |p| format!("{} ({})", p.name, id))
    }

    /// 部隊の種類の id を引く (`None` は先頭の種類)。
    pub(crate) fn resolve_unit_type(&self, id: Option<&str>) -> Result<UnitTypeId, CommandError> {
        match id {
            None => Ok(UnitTypeId(0)),
            Some(t) => self
                .catalog
                .unit_type_by_id(t)
                .ok_or_else(|| CommandError::UnknownUnitType(t.to_string())),
        }
    }


    /// 検証なしでユニットを末尾に追加して採番する (ロード時の初期配置・`SpawnUnit`・`RecruitUnit` から)。
    /// `strength` が `None` なら種類の `max_strength`。
    pub(crate) fn push_unit_of(
        &mut self,
        owner: RealmId,
        province: ProvinceId,
        strength: Option<Fixed>,
        unit_type: UnitTypeId,
    ) -> Result<UnitId, CommandError> {
        let id = UnitId(self.next_unit_id);
        self.next_unit_id = self
            .next_unit_id
            .checked_add(1)
            .ok_or(CommandError::UnitIdsExhausted)?;
        // 採番は単調増加なので末尾に足すだけで ID 昇順が保たれる。
        self.units.push(Unit {
            id,
            owner,
            location: province,
            movement: None,
            strength: strength.unwrap_or_else(|| self.catalog.unit_type(unit_type).max_strength),
            unit_type,
        });
        Ok(id)
    }

    /// 陸プロヴィンスにのみ置ける (`Impassable` 不可)。所属・戦争状態は問わない。
    pub(crate) fn cmd_spawn_unit(
        &mut self,
        owner: RealmId,
        province: ProvinceId,
        unit_type: Option<&str>,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_realm(owner)?;
        self.check_province(province)?;
        let unit_type = self.resolve_unit_type(unit_type)?;
        let id = self.push_unit_of(owner, province, None, unit_type)?;
        let mut events = vec![WorldEvent::UnitSpawned {
            unit: id,
            owner,
            province,
        }];
        // 戦闘中のプロヴィンスに攻撃側の敵として配置されたら防御側に加わる。
        self.join_defender_on_arrival(id, &mut events);
        Ok((
            format!(
                "{} を {} に配置しました",
                self.unit_label(id),
                self.province_label(province)
            ),
            events,
        ))
    }

    pub(crate) fn cmd_disband_unit(
        &mut self,
        unit: UnitId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_unit(unit)?;
        let label = self.unit_label(unit);
        let mut events = vec![WorldEvent::UnitDisbanded { unit }];
        self.remove_from_all_battles(unit, None, &mut events);
        if let Some(idx) = self.unit_index(unit) {
            self.units.remove(idx);
        }
        Ok((format!("{label} を解散しました"), events))
    }

    pub(crate) fn cmd_stop_unit(
        &mut self,
        unit: UnitId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let idx = self.check_unit(unit)?;
        if self.units[idx].movement.take().is_some() {
            let mut events = vec![WorldEvent::UnitMoveCancelled {
                unit,
                reason: MoveCancelReason::Ordered,
            }];
            self.leave_attacking(unit, &mut events);
            Ok((
                format!("{} の移動を中止しました", self.unit_label(unit)),
                events,
            ))
        } else {
            Ok((
                format!("{} は移動していません (変更なし)", self.unit_label(unit)),
                Vec::new(),
            ))
        }
    }

    /// 経路を計算して移動を設定する。`to == location` なら移動を解除する。
    ///
    /// 経路は [`Pathfinder`] を一時生成して求める (作業領域は状態に含めない)。通行可能判定は
    /// [`World::can_enter`] だが、始点 (現在地) は常に可とする (講和後に敵地に取り残された
    /// ユニットが帰れるように)。次の行き先が変わらない再命令では、その辺の進捗を引き継ぐ。
    pub(crate) fn cmd_move_unit(
        &mut self,
        unit: UnitId,
        to: ProvinceId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let idx = self.check_unit(unit)?;
        if to.0 == 0 {
            return Err(CommandError::ReservedProvince);
        }
        if self.province(to).is_none() {
            return Err(CommandError::UnknownProvince(to));
        }
        let (owner, start) = (self.units[idx].owner, self.units[idx].location);
        if to == start {
            return self.cmd_stop_unit(unit);
        }

        let mut finder = Pathfinder::new();
        let path = finder
            .find_path(&self.adjacency, start, to, |p| {
                p == start || self.can_enter(owner, p)
            })
            .ok_or(CommandError::NoPath { unit, to })?;
        let steps: Vec<ProvinceId> = path.provinces.into_iter().skip(1).collect();
        let progress = match &self.units[idx].movement {
            Some(old) if old.path.first() == steps.first() => old.progress,
            _ => Fixed::ZERO,
        };
        let count = steps.len();
        let first = steps.first().copied();
        self.units[idx].movement = Some(Movement {
            path: steps,
            progress,
        });
        let mut events = vec![WorldEvent::UnitMoveOrdered {
            unit,
            to,
            steps: count,
        }];
        // 攻撃側が別の行き先へ向かうよう命令されたら戦闘から抜ける。
        if self
            .attacking_battle(unit)
            .is_some_and(|b| Some(b.province) != first)
        {
            self.leave_attacking(unit, &mut events);
        }
        Ok((
            format!(
                "{} を {} へ移動させます ({} プロヴィンス、経路コスト {})",
                self.unit_label(unit),
                self.province_label(to),
                count,
                path.total_cost
            ),
            events,
        ))
    }

    pub(crate) fn cmd_declare_war(
        &mut self,
        a: RealmId,
        b: RealmId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_realm(a)?;
        self.check_realm(b)?;
        let key = self.war_key(a, b);
        if key.0 == key.1 {
            return Err(CommandError::SameSide { a, b });
        }
        if self.wars.contains(&key) {
            return Err(CommandError::AlreadyAtWar { a: key.0, b: key.1 });
        }
        // M6: 同盟国には宣戦できない。
        if self.is_allied(a, b) {
            return Err(CommandError::Allied { a: key.0, b: key.1 });
        }
        // M5b: 停戦中は宣戦できない。
        self.check_truce(a, b)?;
        // M5b Step 2: 講和の AI を使うシナリオだけ開始日を記録する (`apply_war_declaration` の中)。
        // M6: 同盟・包囲網による自動参戦も続けて適用する ([`crate::diplomacy`])。
        let (ta, tb) = (self.top_realm(a), self.top_realm(b));
        let mut events = Vec::new();
        let joined = self.apply_war_declaration(ta, tb, &mut events);
        Ok((
            format!(
                "{} と {} が戦争状態に入りました{}",
                self.realm_label(key.0),
                self.realm_label(key.1),
                if joined > 0 {
                    format!(" (自動参戦 {joined})")
                } else {
                    String::new()
                }
            ),
            events,
        ))
    }

    /// 講和 (`terms` は [`crate::cession`] を参照)。イベント順は `WarEnded` → (割譲) `ProvinceOwnerChanged` と
    /// 正規化の `StateOwnerChanged` → 残った占領の返還 → 移動の取消 → 戦闘の終了 → 占領の正規化 → 追放。
    /// 成功したら停戦を始める。
    pub(crate) fn cmd_make_peace(
        &mut self,
        a: RealmId,
        b: RealmId,
        terms: PeaceTerms,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_realm(a)?;
        self.check_realm(b)?;
        let key = self.war_key(a, b);
        if key.0 == key.1 {
            return Err(CommandError::SameSide { a, b });
        }
        if !self.wars.contains(&key) {
            return Err(CommandError::NotAtWar { a: key.0, b: key.1 });
        }
        let mut events = Vec::new();
        let (mut restored, mut cancelled) = self.end_war(key, terms, &mut events);
        // M6: 講和した 2 陣営の一方が他方への包囲網の加盟国なら抜ける (自動終了では抜けない)。
        self.leave_coalitions_after_peace(key, &mut events);
        let ceded = events
            .iter()
            .filter(|e| matches!(e, WorldEvent::ProvinceOwnerChanged { .. }))
            .count();
        let (norm_restored, norm_cancelled) = self.normalize_occupation(&mut events);
        restored += norm_restored;
        cancelled += norm_cancelled;
        self.prune_battles(&mut events);
        let (expelled, stranded_disbanded) = self.expel_stranded_units(&mut events);
        self.start_truce(key);
        events.push(WorldEvent::PeaceConcluded {
            a: key.0,
            b: key.1,
            terms,
        });
        Ok((
            format!(
                "{} と {} が講和しました ({}占領解除 {} / 移動取消 {} / 追放 {}{})",
                self.realm_label(key.0),
                self.realm_label(key.1),
                if terms == PeaceTerms::CedeOccupied {
                    format!("割譲 {ceded} / ")
                } else {
                    String::new()
                },
                restored,
                cancelled,
                expelled,
                if stranded_disbanded > 0 {
                    format!(" / 行き場なく解散 {stranded_disbanded}")
                } else {
                    String::new()
                }
            ),
            events,
        ))
    }

    /// `realm` を含む戦争をすべて終了する (`SetParent` / `Annex` の自動終了。宗主・所有の変更前に呼ぶ)。
    /// 戻り値は終了した戦争の数。
    pub(crate) fn end_wars_involving(
        &mut self,
        realm: RealmId,
        events: &mut Vec<WorldEvent>,
    ) -> usize {
        let keys: Vec<(RealmId, RealmId)> = self
            .wars
            .iter()
            .copied()
            .filter(|&(a, b)| a == realm || b == realm)
            .collect();
        for &key in &keys {
            self.end_war(key, PeaceTerms::White, events);
        }
        keys.len()
    }

    /// 占領の正規化: 陸プロヴィンスで `controller != owner` かつ controller の陣営と owner の陣営が
    /// 戦争中でない (同じ陣営を含む) ものを `controller = owner` に戻し、`ProvinceControllerChanged`
    /// を `ProvinceId` 昇順に積む。続けて、中立になった土地にいる、所有国と別の陣営のユニットの移動を
    /// `UnitMoveCancelled { reason: SideChanged }` で取り消す (`UnitId` 昇順)。
    /// 戻り値は (占領を戻したプロヴィンス数, 移動を取り消したユニット数)。
    ///
    /// 宗主・所有の変更 **後** に呼ぶ (陣営は現在の `top_realm` で判定する)。傀儡の独立化や併合で
    /// 戦争をしていない陣営どうしの占領が残るのを防ぐ。`SetController` / `SetOwner` からは呼ばない。
    ///
    /// 取り消しの理由を `WarEnded` と分けるのは、`SetParent` / `Annex` では戦争が終わるのではなく
    /// 陣営の側が変わったから。UI は「戦争終了」と区別して表示できる。
    pub(crate) fn normalize_occupation(&mut self, events: &mut Vec<WorldEvent>) -> (usize, usize) {
        let tops = self.top_realm_table();
        let top = |id: RealmId| Self::top_of(&tops, id);
        let mut neutralized: Vec<ProvinceId> = Vec::new();
        for i in 0..self.provinces.len() {
            let p = &self.provinces[i];
            if p.kind != ProvinceKind::Land {
                continue;
            }
            let Some(controller) = p.controller else {
                continue;
            };
            let owner = self.province_owner(p.id);
            if controller == owner {
                continue;
            }
            let (tc, to) = (top(controller), top(owner));
            let key = if tc <= to { (tc, to) } else { (to, tc) };
            if tc != to && self.wars.contains(&key) {
                continue;
            }
            let id = p.id;
            self.provinces[i].controller = Some(owner);
            neutralized.push(id);
            events.push(WorldEvent::ProvinceControllerChanged {
                province: id,
                old_controller: controller,
                new_controller: owner,
            });
        }
        if neutralized.is_empty() {
            return (0, 0);
        }
        self.lookup_dirty = true;

        let mut cancelled = 0;
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.movement.is_none() || neutralized.binary_search(&u.location).is_err() {
                continue;
            }
            if top(u.owner) == top(self.province_owner(u.location)) {
                continue; // 自陣営の領内にいるので影響なし
            }
            let id = u.id;
            self.units[i].movement = None;
            cancelled += 1;
            events.push(WorldEvent::UnitMoveCancelled {
                unit: id,
                reason: MoveCancelReason::SideChanged,
            });
        }
        (neutralized.len(), cancelled)
    }

    /// 取り残されたユニットの追放: 現在地に入れない (戦争中でない他陣営が支配する) ユニットを、
    /// 最寄りの「入れて敵対ユニットのいない」陸プロヴィンスへ即座に移す (`UnitExpelled`)。
    /// 行き先が無ければ解散する (`UnitDisbanded`)。講和・`SetParent`・`Annex` の後処理の最後に呼ぶ。
    ///
    /// - ユニットは `UnitId` 昇順に処理する (先に移ったユニットは後の判定の敵対ユニットに数えられる)。
    /// - 最寄りは辺コストの最短距離 (Dijkstra)。途中は所有・支配に関係なく通行可能な陸地を通ってよい
    ///   (経路をたどるのではなく即時移動なので、通過する土地の陣営は問わない)。
    /// - 同じ距離なら `ProvinceId` の小さい方。距離は整数、ヒープは `(距離, ID)` の最小順なので決定的。
    ///
    /// 戻り値は (追放したユニット数, 解散したユニット数)。
    pub(crate) fn expel_stranded_units(&mut self, events: &mut Vec<WorldEvent>) -> (usize, usize) {
        self.expel_stranded_units_where(events, |_| true)
    }

    /// [`World::expel_stranded_units`] を、現在地が `at` を満たすユニットだけに行う (降伏で所有が移った県など)。
    pub(crate) fn expel_stranded_units_where(
        &mut self,
        events: &mut Vec<WorldEvent>,
        at: impl Fn(ProvinceId) -> bool,
    ) -> (usize, usize) {
        let stranded: Vec<(UnitId, RealmId, ProvinceId)> = self
            .units
            .iter()
            .filter(|u| at(u.location) && !self.can_enter(u.owner, u.location))
            .map(|u| (u.id, u.owner, u.location))
            .collect();
        let (mut expelled, mut disbanded) = (0, 0);
        for (id, owner, from) in stranded {
            self.remove_from_all_battles(id, None, events);
            match self.nearest_enterable(owner, from) {
                Some(to) => {
                    let idx = self.units.iter().position(|u| u.id == id).expect("unit exists");
                    self.units[idx].location = to;
                    self.units[idx].movement = None;
                    expelled += 1;
                    events.push(WorldEvent::UnitExpelled { unit: id, from, to });
                }
                None => {
                    self.units.retain(|u| u.id != id);
                    disbanded += 1;
                    events.push(WorldEvent::UnitDisbanded { unit: id });
                }
            }
        }
        (expelled, disbanded)
    }

    /// `from` から最も近い、`owner` が入れて敵対ユニットのいない陸プロヴィンス (`from` 自身を除く)。
    fn nearest_enterable(&self, owner: RealmId, from: ProvinceId) -> Option<ProvinceId> {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        let graph = self.adjacency();
        let n = graph.num_provinces();
        if usize::from(from.0) >= n {
            return None;
        }
        let mut dist = vec![u64::MAX; n];
        let mut heap = BinaryHeap::new();
        dist[usize::from(from.0)] = 0;
        heap.push(Reverse((0u64, from.0)));
        while let Some(Reverse((d, u))) = heap.pop() {
            if d > dist[usize::from(u)] {
                continue;
            }
            let p = ProvinceId(u);
            if p != from && self.can_enter(owner, p) && !self.has_hostile_unit(owner, p) {
                return Some(p);
            }
            for e in graph.neighbors(p) {
                let passable = self
                    .province(e.to)
                    .is_some_and(|q| q.kind.is_land_passable());
                if !passable {
                    continue;
                }
                let nd = d + u64::from(e.cost);
                let slot = &mut dist[usize::from(e.to.0)];
                if nd < *slot {
                    *slot = nd;
                    heap.push(Reverse((nd, e.to.0)));
                }
            }
        }
        None
    }

    /// 戦争終了処理 (講和・自動終了で共通)。戻り値は (占領を戻したプロヴィンス数, 移動を取り消したユニット数)。
    /// M5b: `terms` が `CedeOccupied` なら、占領を戻す前に双方間の占領地を支配者の所有に移す
    /// (`WarEnded` の直後。[`crate::cession`])。
    pub(crate) fn end_war(
        &mut self,
        key: (RealmId, RealmId),
        terms: PeaceTerms,
        events: &mut Vec<WorldEvent>,
    ) -> (usize, usize) {
        let (a, b) = key;
        self.wars.remove(&key);
        // M5b Step 2: 開始日とその組の保留中の講和の提案も消す。
        self.forget_war(key);
        events.push(WorldEvent::WarEnded { a, b });

        // 0. (M5b) 割譲講和: 占領地の所有を支配者へ移す。残る占領 (本来の首都など) は下の 1. で戻る。
        if terms == PeaceTerms::CedeOccupied {
            let cessions = self.peace_cessions(a, b);
            self.cede_provinces(&cessions, events);
        }

        let tops = self.top_realm_table();
        let top = |id: RealmId| Self::top_of(&tops, id);
        let opposed = |x: RealmId, y: RealmId| (x == a && y == b) || (x == b && y == a);

        // 1. 当事者の陣営間の占領を所有国へ戻す。
        let mut restored = 0;
        for i in 0..self.provinces.len() {
            let p = &self.provinces[i];
            if p.kind != ProvinceKind::Land {
                continue;
            }
            let Some(controller) = p.controller else {
                continue;
            };
            let owner = self.province_owner(p.id);
            if opposed(top(owner), top(controller)) {
                let id = p.id;
                self.provinces[i].controller = Some(owner);
                restored += 1;
                events.push(WorldEvent::ProvinceControllerChanged {
                    province: id,
                    old_controller: controller,
                    new_controller: owner,
                });
            }
        }
        if restored > 0 {
            self.lookup_dirty = true;
        }

        // 2. 相手陣営の領内 (所有または占領) にいるユニットの移動を取り消す。
        let mut cancelled = 0;
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.movement.is_none() {
                continue;
            }
            let side = top(u.owner);
            let other = if side == a {
                b
            } else if side == b {
                a
            } else {
                continue;
            };
            let owner_top = top(self.province_owner(u.location));
            let controller_top = self
                .province(u.location)
                .and_then(|p| p.controller)
                .map(top);
            if owner_top == other || controller_top == Some(other) {
                let id = u.id;
                self.units[i].movement = None;
                cancelled += 1;
                events.push(WorldEvent::UnitMoveCancelled {
                    unit: id,
                    reason: MoveCancelReason::WarEnded,
                });
            }
        }

        // 3. 戦争中でなくなった陣営どうしの戦闘を損害なしで終了する (攻撃側の移動は 2. のとおり)。
        self.prune_battles(events);
        (restored, cancelled)
    }
}

#[cfg(test)]
#[path = "units_tests.rs"]
pub(crate) mod tests;
