//! M7d-2: 施設のレベルの増減・枠の計算と、画面や道具が使う読み取り。

use std::cell::OnceCell;
use std::collections::BTreeSet;

use super::Buildings;
use crate::fixed::Fixed;
use crate::modifiers::{Modifier, ModifierTarget};
use crate::projects::{whole_count, Project, ProjectTarget};
use crate::script::{Bindings, ScopeKey};
use crate::types::{ModifierPlace, RealmId, WorldEvent};
use crate::world::World;

/// 場所 1 つの、施設 1 種の数。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PlaceBuilding {
    /// 施設の番号 ([`Buildings::buildings`] の添字)。
    pub building: usize,
    /// 建っているレベル。
    pub level: u32,
    /// 進行中のプロジェクトが建てている数 (占領で止まっているものも数える)。
    pub constructing: u32,
    /// 進行中のプロジェクトが取り除こうとしている数。
    pub removing: u32,
}

/// 場所 1 つの、枠のまとまり 1 つの使い方。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BuildingSlots {
    /// 枠の数。後から減ると、使っている数より小さいことがある。
    pub slots: u32,
    /// 建っているレベルの合計。
    pub built: u32,
    /// 建設中で、新しい枠を取っている数。
    pub constructing: u32,
    /// 同じまとまりの中で転換している数 (取り除く側の枠を使うので、新しい枠は取らない)。
    pub converting: u32,
}

impl BuildingSlots {
    /// 使っている枠の数 (レベルの合計 + 建設中)。
    pub fn used(&self) -> u32 {
        self.built.saturating_add(self.constructing)
    }

    /// 空いている枠の数。
    pub fn free(&self) -> u32 {
        self.slots.saturating_sub(self.used())
    }
}

/// 場所の種類と ID (誤りの文と道具用)。
pub(crate) fn place_id(key: ScopeKey) -> String {
    format!("{} {}", key.kind().name(), key.id().unwrap_or(0))
}

impl Buildings {
    /// `p` が建設中に新しく取る枠のまとまり。同じまとまりの中での転換なら `None`。
    pub(crate) fn slot_taken_by(&self, p: &Project) -> Option<usize> {
        let group = |b: Option<usize>| b.and_then(|b| self.buildings[b].slot_group);
        group(p.builds).filter(|&g| group(p.removes) != Some(g))
    }
}

impl World {
    // ---- 読み取り ----

    /// 施設の定義 (静的データ)。
    pub fn buildings(&self) -> &Buildings {
        &self.buildings
    }

    /// 施設の効果 (1 レベルあたりの強さ。定数は [`Modifier::effects`]、式は [`Modifier::strengths`])。
    pub fn building_modifier(&self, building: usize) -> Option<&Modifier> {
        self.buildings.get(building)?;
        self.modifiers.get(self.modifiers.building_index(building as u16))
    }

    /// `place` に建っている施設のレベル (無ければ 0)。
    pub fn building_level(&self, place: ModifierPlace, building: usize) -> u32 {
        self.level_at(place.key(), building as u16)
    }

    pub(crate) fn level_at(&self, key: ScopeKey, building: u16) -> u32 {
        self.building_levels.get(&(building, key)).copied().unwrap_or(0)
    }

    /// 施設がどこかに建っているか。
    pub(crate) fn has_building_anywhere(&self, building: u16) -> bool {
        self.building_holders(building).next().is_some()
    }

    /// 施設が建っている場所 (昇順)。
    pub(crate) fn building_holders(&self, building: u16) -> impl Iterator<Item = ScopeKey> + '_ {
        self.building_levels
            .range((building, ScopeKey::Global)..)
            .take_while(move |((b, _), _)| *b == building)
            .map(|(&(_, key), _)| key)
    }

    /// `place` の施設のうち、レベル・建設中・取り除き中のどれかが 1 以上のもの (定義の順)。
    pub fn place_buildings(&self, place: ModifierPlace) -> Vec<PlaceBuilding> {
        let works = self.building_works(place.key());
        self.buildings
            .order
            .iter()
            .filter(|&&b| self.buildings.buildings[b].scope == place.key().kind())
            .map(|&b| self.place_building_with(place, b, &works))
            .filter(|b| b.level > 0 || b.constructing > 0 || b.removing > 0)
            .collect()
    }

    /// `place` の施設 `building` のレベル・建設中・取り除き中の数。
    pub fn place_building(&self, place: ModifierPlace, building: usize) -> PlaceBuilding {
        self.place_building_with(place, building, &self.building_works(place.key()))
    }

    fn place_building_with(&self, place: ModifierPlace, building: usize, works: &[u16]) -> PlaceBuilding {
        let count = |of: &dyn Fn(&Project) -> Option<usize>| {
            works.iter().filter(|&&k| of(&self.projects.projects()[usize::from(k)]) == Some(building)).count() as u32
        };
        PlaceBuilding {
            building,
            level: self.building_level(place, building),
            constructing: count(&|p| p.builds),
            removing: count(&|p| p.removes),
        }
    }

    /// `place` の枠の数 (小数は切り捨て、0 より小さければ 0)。式の評価に失敗したら、その理由。
    pub fn building_slots(&self, place: ModifierPlace, group: usize) -> Result<u32, String> {
        let g = self.buildings.groups.get(group).ok_or("枠のまとまりがありません")?;
        if g.scope != place.key().kind() {
            return Err("場所の種類が違います".into());
        }
        let v = self.eval_amount(&g.slots, Bindings::for_key(place.key()), &OnceCell::new())?;
        Ok(whole_count(v))
    }

    /// `place` の枠の数と使い方。式の評価に失敗したら、その理由。
    pub fn building_slot_usage(&self, place: ModifierPlace, group: usize) -> Result<BuildingSlots, String> {
        self.slot_usage_with(place, group, &self.building_works(place.key()))
    }

    fn slot_usage_with(&self, place: ModifierPlace, group: usize, works: &[u16]) -> Result<BuildingSlots, String> {
        let slots = self.building_slots(place, group)?;
        let data = &self.buildings;
        let (mut constructing, mut converting) = (0, 0);
        for &k in works {
            let p = &self.projects.projects()[usize::from(k)];
            if data.slot_taken_by(p) == Some(group) {
                constructing += 1;
            } else if p.builds.is_some_and(|b| data.buildings[b].slot_group == Some(group)) {
                converting += 1;
            }
        }
        let levels = data.groups[group].members.iter().map(|&b| u64::from(self.building_level(place, b)));
        Ok(BuildingSlots {
            slots,
            built: u32::try_from(levels.sum::<u64>()).unwrap_or(u32::MAX),
            constructing,
            converting,
        })
    }

    /// `place` の施設の、今のレベルでの効果の合計 (書いた順の `(対象, (加算, 倍率))`)。式で決まる強さは最後に評価した値で、
    /// 建ったばかりでまだ評価していなければ `None`。
    pub fn building_effects(&self, place: ModifierPlace, building: usize) -> Vec<(ModifierTarget, Option<(Fixed, Fixed)>)> {
        if self.buildings.get(building).is_none() {
            return Vec::new();
        }
        self.modifier_strengths(self.modifiers.building_index(building as u16), place.key())
    }

    /// 陣営 (最上位) ごとの、使っている施設のレベルの合計 (`index == RealmId.0`。中は施設の番号ごと)。
    /// 県の施設は県の支配国、ステートの施設は [`World::state_controller`] の陣営に数える。
    pub fn building_totals(&self) -> Vec<Vec<u64>> {
        let mut out = vec![vec![0; self.buildings.buildings.len()]; self.realms.len()];
        for (&(b, key), &level) in &self.building_levels {
            let user = match key {
                ScopeKey::State(s) => self.state_controller(s),
                ScopeKey::Province(p) => self.province(p).and_then(|p| p.controller).unwrap_or(RealmId(0)),
                ScopeKey::Global | ScopeKey::Realm(_) => continue,
            };
            out[usize::from(self.top_realm(user).0)][usize::from(b)] += u64::from(level);
        }
        out
    }

    /// 施設か、施設を増減させる進行中のプロジェクトがある場所 (昇順)。
    pub fn building_places(&self) -> Vec<ModifierPlace> {
        let built = self.building_levels.keys().filter_map(|&(_, key)| ModifierPlace::from_key(key));
        let works = self
            .active_projects
            .keys()
            .filter(|&&(_, k, _)| self.projects.projects()[usize::from(k)].changes_buildings())
            .filter_map(|&(_, _, t)| t.place());
        built.chain(works).collect::<BTreeSet<_>>().into_iter().collect()
    }

    /// 施設の一覧 (コンソールの `buildings` と `gsg-mcp` 用)。県を渡すと、その県と、県のあるステートを出す。
    /// 省略時は、施設か建設中のものがあるすべての場所。
    pub fn building_lines(&self, place: Option<ModifierPlace>) -> Vec<String> {
        let data = &self.buildings;
        if !data.present {
            return vec!["このシナリオには buildings.json がありません".to_string()];
        }
        let places: Vec<ModifierPlace> = match place {
            Some(p) => {
                let state = match p {
                    ModifierPlace::Province(id) => self.province(id).and_then(|p| p.state_id).filter(|s| s.0 != 0),
                    ModifierPlace::State(_) => None,
                };
                std::iter::once(p).chain(state.map(ModifierPlace::State)).collect()
            }
            None => self.building_places(),
        };
        if places.is_empty() {
            return vec!["施設のある場所はありません".to_string()];
        }
        let mut out = Vec::new();
        for place in places {
            let name = match place {
                ModifierPlace::State(s) => self.state(s).map_or("?", |s| s.name.as_str()),
                ModifierPlace::Province(p) => self.province(p).map_or("?", |p| p.name.as_str()),
            };
            out.push(format!("{} {name}:", place_id(place.key())));
            for (g, group) in data.groups.iter().enumerate().filter(|(_, g)| g.scope == place.key().kind()) {
                out.push(match self.building_slot_usage(place, g) {
                    Ok(u) => format!(
                        "  枠 {}: {} / {} (建設中 {}、転換中 {})",
                        group.id,
                        u.used(),
                        u.slots,
                        u.constructing,
                        u.converting
                    ),
                    Err(e) => format!("  枠 {}: ? ({e})", group.id),
                });
            }
            for b in self.place_buildings(place) {
                let def = &data.buildings[b.building];
                let max = def.max_level.map(|m| format!(" / {m}")).unwrap_or_default();
                out.push(format!(
                    "  {}: レベル {}{max} (建設中 {}、取り除き中 {})",
                    def.id, b.level, b.constructing, b.removing
                ));
            }
        }
        out
    }

    // ---- 建設の条件 ----

    /// `key` を対象に進行中の、施設を増減させるプロジェクトの番号。
    pub(crate) fn building_works(&self, key: ScopeKey) -> Vec<u16> {
        if !self.projects.changes_buildings() {
            return Vec::new();
        }
        self.active_projects
            .keys()
            .filter(|&&(_, k, t)| {
                t.place().is_some_and(|p| p.key() == key) && self.projects.projects()[usize::from(k)].changes_buildings()
            })
            .map(|&(_, k, _)| k)
            .collect()
    }

    /// プロジェクト `p` の施設の条件 (枠・最大レベル・取り除くもの) を満たすか。`works` は `target` の
    /// [`World::building_works`]。
    pub(crate) fn check_project_buildings(&self, p: &Project, target: ProjectTarget, works: &[u16]) -> Result<(), String> {
        let Some(place) = target.place().filter(|_| p.changes_buildings()) else {
            return Ok(());
        };
        if let Some(r) = p.removes {
            let b = self.place_building_with(place, r, works);
            if b.level <= b.removing {
                return Err(format!("取り除く施設 `{}` がありません", self.buildings.buildings[r].id));
            }
        }
        let Some(b) = p.builds else {
            return Ok(());
        };
        let def = &self.buildings.buildings[b];
        if let Some(max) = def.max_level {
            let b = self.place_building_with(place, b, works);
            if b.level.saturating_add(b.constructing) >= max {
                return Err(format!("施設 `{}` は最大レベルです (建設中を含む)", def.id));
            }
        }
        if let Some(g) = self.buildings.slot_taken_by(p) {
            if self.slot_usage_with(place, g, works)?.free() == 0 {
                return Err(format!("施設の枠 `{}` が空いていません", self.buildings.groups[g].id));
            }
        }
        Ok(())
    }

    // ---- 増減 ----

    /// レベルを `level` にする。変わったときだけイベントを出す。0 になったら、保持している式の強さも捨てる。
    fn set_building_level(&mut self, place: ModifierPlace, building: u16, level: u32, events: &mut Vec<WorldEvent>) {
        let key = place.key();
        let from = self.level_at(key, building);
        if from == level {
            return;
        }
        if level == 0 {
            self.building_levels.remove(&(building, key));
            let m = usize::from(self.modifiers.building_index(building));
            if let Some(held) = self.held.modifiers.get_mut(m) {
                held.remove(&key);
            }
        } else {
            self.building_levels.insert((building, key), level);
        }
        events.push(WorldEvent::BuildingChanged {
            place,
            building: self.buildings.buildings[usize::from(building)].id.clone(),
            from,
            to: level,
        });
    }

    /// プロジェクトの完成: 取り除いてから建てる (枠と最大レベルは、始めるときに確保してある)。
    pub(crate) fn finish_project_buildings(&mut self, p: &Project, target: ProjectTarget, events: &mut Vec<WorldEvent>) {
        let Some(place) = target.place() else { return };
        if let Some(r) = p.removes {
            let level = self.building_level(place, r).saturating_sub(1);
            self.set_building_level(place, r as u16, level, events);
        }
        if let Some(b) = p.builds {
            let level = self.building_level(place, b).saturating_add(1);
            self.set_building_level(place, b as u16, level, events);
        }
    }

    /// 効果 `change_building` の本体: レベルを `by` (小数は 0 に近いほうへ切り捨て) だけ増減する。
    /// 0 と、`max_level`・枠のそれぞれから建設中の分を引いた残りで止まる (すでに超えている分は減らさない)。
    pub(crate) fn change_building(
        &mut self,
        place: ModifierPlace,
        building: u16,
        by: Fixed,
        events: &mut Vec<WorldEvent>,
    ) -> Result<(), String> {
        if !self.is_evaluated_entity(place.key()) {
            return Err("施設を置けるのは、ID 1 以上のステートと陸の県だけです".into());
        }
        let b = usize::from(building);
        let now = i64::from(self.building_level(place, b));
        let by = by.raw() / Fixed::SCALE;
        let mut next = now.saturating_add(by).clamp(0, i64::from(u32::MAX));
        if by > 0 {
            let works = self.building_works(place.key());
            let def = &self.buildings.buildings[b];
            let mut limit = i64::MAX;
            if let Some(max) = def.max_level {
                let constructing = self.place_building_with(place, b, &works).constructing;
                limit = limit.min(i64::from(max) - i64::from(constructing));
            }
            if let Some(g) = def.slot_group {
                limit = limit.min(now + i64::from(self.slot_usage_with(place, g, &works)?.free()));
            }
            next = next.min(limit).max(now);
        }
        self.set_building_level(place, building, next as u32, events);
        Ok(())
    }

    /// `state_hash` に書く節 (`buildings.json` があるときだけ呼ばれる)。
    pub(crate) fn buildings_hash_bytes(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&(self.building_levels.len() as u64).to_le_bytes());
        for (&(b, key), &level) in &self.building_levels {
            out.extend_from_slice(&b.to_le_bytes());
            key.encode(out);
            out.extend_from_slice(&level.to_le_bytes());
        }
    }
}
