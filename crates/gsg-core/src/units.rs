//! ユニット・戦争状態・移動・占領 (M3b)。
//!
//! - ユニットの追加・解散・移動命令・停止と、宣戦・講和は [`SimCommand`](crate::SimCommand) から
//!   (`command.rs` が検証後にここの関数を呼ぶ)。
//! - 移動の進行と占領は [`World::step`] の中で `UnitId` 昇順に 1 体ずつ処理する。
//!
//! ## tick 処理の順序と性質
//!
//! 1. 時計を進める (日・月イベント)。
//! 2. ユニットを **`UnitId` 昇順** に処理する。移動中なら `progress += rules.unit_speed`。
//!    現在地→次の行き先の辺コストに達したら、その時点で進入可否 ([`World::can_enter`]) と
//!    敵対ユニットの有無を再判定し、入れれば 1 プロヴィンス進む (余りの進捗は持ち越す)。
//!    **1 tick に進めるのは最大 1 プロヴィンス**。入れなければ移動を中止する。
//! 3. 進んだユニットについて、その場で占領判定をする (解放 / 占領)。
//!
//! 同じ tick の中では ID の小さいユニットが先に動き、その結果 (占領・位置) を ID の大きい
//! ユニットの判定が見る。例えば敵どうしが同じプロヴィンスへ同じ tick に入ろうとすると、
//! ID の小さい方が入り、大きい方は `UnitMoveBlocked { reason: HostileUnit }` になる。
//!
//! ## 戦争終了処理 (講和・自動終了で共通)
//!
//! 当事者の陣営 (最上位 Realm とその配下) どうしの占領を所有国へ戻し、相手陣営の領内にいる
//! ユニットの移動を `UnitMoveCancelled { reason: WarEnded }` で取り消す。陣営は宗主・所有を
//! 変える **前** の状態で判定する (`SetParent` / `Annex` は先にこの処理をしてから付け替える)。

use crate::fixed::Fixed;
use crate::pathfind::Pathfinder;
use crate::types::{
    CommandError, MoveBlockReason, MoveCancelReason, Movement, ProvinceId, ProvinceKind, RealmId,
    Unit, UnitId, WorldEvent,
};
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
        let speed = self.scenario.rules.unit_speed().raw();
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

    /// 1 tick 分のユニット移動と占領 (`UnitId` 昇順)。
    pub(crate) fn process_units(&mut self, events: &mut Vec<WorldEvent>) {
        let speed = self.scenario.rules.unit_speed();
        for i in 0..self.units.len() {
            let unit = &mut self.units[i];
            let Some(mv) = unit.movement.as_mut() else {
                continue;
            };
            mv.progress += speed;
            let (id, owner, from, next, progress) =
                (unit.id, unit.owner, unit.location, mv.path[0], mv.progress);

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
            self.occupy(owner, next, events);
            if arrived {
                events.push(WorldEvent::UnitArrived { unit: id, at: next });
            }
        }
    }

    /// `owner` のユニットが `p` に入った直後の占領判定。
    ///
    /// `p` の controller が `owner` と戦争中なら、所有国が `owner` と同じ陣営なら所有国へ戻し (解放)、
    /// そうでなければ `owner` が占領する。
    fn occupy(&mut self, owner: RealmId, p: ProvinceId, events: &mut Vec<WorldEvent>) {
        let Some(old) = self.province(p).and_then(|prov| prov.controller) else {
            return;
        };
        if !self.at_war(owner, old) {
            return;
        }
        let prov_owner = self.province_owner(p);
        let new = if self.same_top_realm(prov_owner, owner) {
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

    /// 検証なしでユニットを末尾に追加して採番する (ロード時の初期配置と `SpawnUnit` から)。
    pub(crate) fn push_unit(
        &mut self,
        owner: RealmId,
        province: ProvinceId,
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
        });
        Ok(id)
    }

    /// 陸プロヴィンスにのみ置ける (`Impassable` 不可)。所属・戦争状態は問わない。
    pub(crate) fn cmd_spawn_unit(
        &mut self,
        owner: RealmId,
        province: ProvinceId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        self.check_realm(owner)?;
        self.check_province(province)?;
        let id = self.push_unit(owner, province)?;
        Ok((
            format!(
                "{} を {} に配置しました",
                self.unit_label(id),
                self.province_label(province)
            ),
            vec![WorldEvent::UnitSpawned {
                unit: id,
                owner,
                province,
            }],
        ))
    }

    pub(crate) fn cmd_disband_unit(
        &mut self,
        unit: UnitId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let idx = self.check_unit(unit)?;
        let label = self.unit_label(unit);
        self.units.remove(idx);
        Ok((
            format!("{label} を解散しました"),
            vec![WorldEvent::UnitDisbanded { unit }],
        ))
    }

    pub(crate) fn cmd_stop_unit(
        &mut self,
        unit: UnitId,
    ) -> Result<(String, Vec<WorldEvent>), CommandError> {
        let idx = self.check_unit(unit)?;
        if self.units[idx].movement.take().is_some() {
            Ok((
                format!("{} の移動を中止しました", self.unit_label(unit)),
                vec![WorldEvent::UnitMoveCancelled {
                    unit,
                    reason: MoveCancelReason::Ordered,
                }],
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
        self.units[idx].movement = Some(Movement {
            path: steps,
            progress,
        });
        Ok((
            format!(
                "{} を {} へ移動させます ({} プロヴィンス、経路コスト {})",
                self.unit_label(unit),
                self.province_label(to),
                count,
                path.total_cost
            ),
            vec![WorldEvent::UnitMoveOrdered {
                unit,
                to,
                steps: count,
            }],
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
        self.wars.insert(key);
        Ok((
            format!(
                "{} と {} が戦争状態に入りました",
                self.realm_label(key.0),
                self.realm_label(key.1)
            ),
            vec![WorldEvent::WarDeclared { a: key.0, b: key.1 }],
        ))
    }

    pub(crate) fn cmd_make_peace(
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
        if !self.wars.contains(&key) {
            return Err(CommandError::NotAtWar { a: key.0, b: key.1 });
        }
        let mut events = Vec::new();
        let (restored, cancelled) = self.end_war(key, &mut events);
        Ok((
            format!(
                "{} と {} が講和しました (占領解除 {} / 移動取消 {})",
                self.realm_label(key.0),
                self.realm_label(key.1),
                restored,
                cancelled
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
            self.end_war(key, events);
        }
        keys.len()
    }

    /// 戦争終了処理 (講和・自動終了で共通)。戻り値は (占領を戻したプロヴィンス数, 移動を取り消したユニット数)。
    fn end_war(
        &mut self,
        key: (RealmId, RealmId),
        events: &mut Vec<WorldEvent>,
    ) -> (usize, usize) {
        let (a, b) = key;
        self.wars.remove(&key);
        events.push(WorldEvent::WarEnded { a, b });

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
        (restored, cancelled)
    }
}

#[cfg(test)]
#[path = "units_tests.rs"]
mod tests;
