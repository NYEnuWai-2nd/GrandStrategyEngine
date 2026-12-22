//! M7d-2: 施設 (プロジェクトなどで建った後に、県やステートに残るもの)。
//!
//! # データ
//! 任意のファイル `data/buildings.json` ([`BUILDINGS_FILE`]) に書く。無いシナリオでは何も起きず、
//! `data_hash`・`state_hash`・セーブの中身は変わらない。
//!
//! ```json
//! {
//!   "slot_groups": [ { "id": "industry", "scope": "state", "slots": "state.industry_slots" } ],
//!   "buildings": [
//!     { "id": "mill", "scope": "state", "slot_group": "industry",
//!       "effects": [ { "target": "resource_income", "resource": "supply", "add": 2 } ] },
//!     { "id": "fort", "scope": "province", "max_level": 3,
//!       "effects": [ { "target": "unit_defense", "mult": 0.1 } ] }
//!   ],
//!   "initial": [ { "state": 3, "levels": { "mill": 2 } } ]
//! }
//! ```
//!
//! - `slot_groups`: 枠を分け合うまとまり。`slots` は数か、その場所 (`state` か `province`) を束縛した `fixed` の式で、
//!   使うたびに評価する (小数は切り捨て、0 より小さければ 0)。
//! - `buildings`: 置く場所 `scope`、枠のまとまり `slot_group` と最大レベル `max_level` (少なくとも片方)、
//!   1 レベルあたりの効果 `effects` (書き方は同じ `scope` の修正値と同じ)。
//! - `initial`: 開始時のレベル。変数と数値の最初の評価の後に、枠と最大レベルを確かめる。
//!
//! # 動き
//! レベルは場所に付く。国には付かないので、占領や講和では変わらず、支配している側が効果を受ける。
//! 増減するのは、`builds`・`removes` を書いたプロジェクト ([`crate::projects`]) の完了と、効果 `change_building` だけ。
//! 枠は、建っているレベルの合計と、進行中のプロジェクトが建てている数で使う。進行中の数は保存せず、
//! `World::active_projects` から数える。
//!
//! 効果は [`crate::modifiers`] の「場所の修正値」として、ほかの修正値と同じ計算に入る。定数の強さはレベルが
//! 変わった瞬間に、式の強さは次の日の評価から反映する。
//!
//! # 決定論
//! 施設の番号は id の昇順で決めるので、定義の書き順は `state_hash` とセーブに影響しない。レベルは `state_hash`
//! (`buildings.json` があるときだけ足す節) と `WorldSave` (v13) の対象。

mod run;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::fixed::Fixed;
use crate::modifiers::{Modifier, ModifierEffectDef, Modifiers};
use crate::projects::Amount;
use crate::script::{Compiler, ScopeKey, ScopeKind, ValueType};
use crate::scripted::{check_id, MAX_ENTRIES};
use crate::stats::StrengthDef;
use crate::types::{ModifierPlace, ProvinceId, StateId};
use crate::world::World;

pub use run::{BuildingSlots, PlaceBuilding};

/// 施設の定義ファイル (アセットからの相対パス)。
pub const BUILDINGS_FILE: &str = "data/buildings.json";
/// 施設の効果の id の接頭辞 ([`Modifier::id`])。
const MODIFIER_PREFIX: &str = "building.";

// ---- ファイルの形 ----

/// `data/buildings.json` の中身。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingsFile {
    #[serde(default)]
    pub slot_groups: Vec<SlotGroupDef>,
    #[serde(default)]
    pub buildings: Vec<BuildingDef>,
    #[serde(default)]
    pub initial: Vec<InitialLevelsDef>,
}

/// `slot_groups` の 1 要素。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotGroupDef {
    pub id: String,
    /// `state` か `province`。
    pub scope: ScopeKind,
    /// 枠の数 (数か、その場所を束縛した `fixed` の式)。
    pub slots: StrengthDef,
    /// 表示名のキー (省略時は `building_group.<id>`)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// `buildings` の 1 要素。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingDef {
    pub id: String,
    /// `state` か `province`。
    pub scope: ScopeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_level: Option<u32>,
    /// 1 レベルあたりの効果。
    #[serde(default)]
    pub effects: Vec<ModifierEffectDef>,
    /// 表示名のキー (省略時は `building.<id>`)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// アイコンの名前 (画面が解釈する。ここでは中身を確かめない)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// `initial` の 1 要素 (`state` か `province` のどちらか 1 つ)。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitialLevelsDef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StateId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub province: Option<ProvinceId>,
    /// 施設の id → レベル。
    pub levels: BTreeMap<String, u32>,
}

// ---- 検証済みの形 ----

/// 枠を分け合うまとまり (検証済み)。
#[derive(Clone, Debug)]
pub struct SlotGroup {
    pub id: String,
    /// 表示名のキー。
    pub name: String,
    pub scope: ScopeKind,
    /// この枠を使う施設の番号 (昇順)。
    pub members: Vec<usize>,
    source: StrengthDef,
    /// 枠の数 (変数を読んだ後に [`link`] が入れる)。
    slots: Amount,
}

/// 施設 (検証済み)。効果は [`World::building_modifier`] で引く。
#[derive(Clone, Debug)]
pub struct Building {
    pub id: String,
    /// 表示名のキー。
    pub name: String,
    /// 説明のキー (`building.<id>.desc`)。
    pub desc: String,
    pub icon: Option<String>,
    /// 置く場所 (`State` か `Province`)。
    pub scope: ScopeKind,
    /// [`Buildings::groups`] の添字。
    pub slot_group: Option<usize>,
    pub max_level: Option<u32>,
}

/// 施設の静的データ (`data/buildings.json`)。
#[derive(Clone, Debug, Default)]
pub struct Buildings {
    /// ファイルがあったか。
    pub(crate) present: bool,
    /// `data_hash` に書く正規の並び (ファイルの内容を JSON にしたもの)。
    pub(crate) canonical: Vec<u8>,
    /// 枠のまとまり (定義の順)。
    groups: Vec<SlotGroup>,
    /// 施設 (id 昇順。添字が施設の番号)。
    buildings: Vec<Building>,
    /// 定義の順に並べた施設の番号。
    order: Vec<usize>,
}

impl Buildings {
    pub fn is_present(&self) -> bool {
        self.present
    }

    /// 枠のまとまり (定義の順)。
    pub fn groups(&self) -> &[SlotGroup] {
        &self.groups
    }

    pub fn group_index(&self, id: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.id == id)
    }

    /// 施設 (id 昇順。添字が施設の番号)。
    pub fn buildings(&self) -> &[Building] {
        &self.buildings
    }

    pub fn get(&self, building: usize) -> Option<&Building> {
        self.buildings.get(building)
    }

    /// id から施設の番号を引く。
    pub fn index(&self, id: &str) -> Option<usize> {
        self.buildings.binary_search_by(|b| b.id.as_str().cmp(id)).ok()
    }

    /// 定義の順に並べた施設の番号 (一覧の並び)。
    pub fn definition_order(&self) -> &[usize] {
        &self.order
    }
}

/// 施設を置けるスコープか。
fn is_place_scope(s: ScopeKind) -> bool {
    matches!(s, ScopeKind::State | ScopeKind::Province)
}

/// `buildings.json` を検証して `world` に入れる (`modifiers.json` の後、`variables.json` の前)。効果は修正値の末尾に足し、
/// 開始時のレベルも入れる。枠の式の型付けは [`link`]、開始時のレベルの検査は [`check_initial`]。誤りはまとめて返す。
pub(crate) fn install(world: &mut World, file: &BuildingsFile) -> Result<(), Vec<String>> {
    if file.slot_groups.len() > MAX_ENTRIES || file.buildings.len() > MAX_ENTRIES {
        return Err(vec![format!("slot_groups と buildings はそれぞれ {MAX_ENTRIES} 個までです")]);
    }
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();
    let mut groups = Vec::new();
    for g in &file.slot_groups {
        check_id(&mut errors, &mut seen, "slot_group", &g.id);
        if !is_place_scope(g.scope) {
            errors.push(format!("slot_group `{}`: scope は state か province です", g.id));
        }
        groups.push(SlotGroup {
            id: g.id.clone(),
            name: g.name.clone().unwrap_or_else(|| format!("building_group.{}", g.id)),
            scope: g.scope,
            members: Vec::new(),
            source: g.slots.clone(),
            slots: Amount::Value(Fixed::ZERO),
        });
    }
    let mut seen = BTreeSet::new();
    let mut list = Vec::new();
    for b in &file.buildings {
        let at = format!("building `{}`", b.id);
        check_id(&mut errors, &mut seen, "building", &b.id);
        if !is_place_scope(b.scope) {
            errors.push(format!("{at}: scope は state か province です"));
            continue;
        }
        let slot_group = b.slot_group.as_ref().and_then(|id| {
            let found = groups.iter().position(|g| g.id == *id);
            match found.map(|g| groups[g].scope) {
                None => errors.push(format!("{at}: 枠のまとまり `{id}` は slot_groups にありません")),
                Some(s) if s != b.scope => errors.push(format!(
                    "{at}: scope が {} ですが、枠のまとまり `{id}` は {} です",
                    b.scope.name(),
                    s.name()
                )),
                Some(_) => {}
            }
            found
        });
        if b.slot_group.is_none() && b.max_level.is_none() {
            errors.push(format!("{at}: slot_group と max_level の少なくとも片方を書いてください"));
        }
        if b.max_level == Some(0) {
            errors.push(format!("{at}: max_level は 1 以上です"));
        }
        if b.effects.len() > crate::modifiers::MAX_MODIFIER_EFFECTS {
            errors.push(format!("{at}: effects は {} 個以下です", crate::modifiers::MAX_MODIFIER_EFFECTS));
        }
        let (effects, strengths) =
            crate::modifiers::compile_effects(world, &world.modifiers.stats, &at, b.scope, &b.effects, &mut errors);
        let name = b.name.clone().unwrap_or_else(|| format!("building.{}", b.id));
        list.push((
            Building {
                id: b.id.clone(),
                name: name.clone(),
                desc: format!("building.{}.desc", b.id),
                icon: b.icon.clone(),
                scope: b.scope,
                slot_group,
                max_level: b.max_level,
            },
            Modifier {
                id: format!("{MODIFIER_PREFIX}{}", b.id),
                name,
                scope: b.scope,
                when: None,
                effects,
                strengths,
                building: Some(0),
            },
        ));
    }
    list.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    let mut mods = Modifiers::clone(&world.modifiers);
    let mut buildings = Vec::with_capacity(list.len());
    for (i, (b, mut m)) in list.into_iter().enumerate() {
        if let Some(g) = b.slot_group {
            groups[g].members.push(i);
        }
        m.building = Some(i as u16);
        mods.push_building(m);
        buildings.push(b);
    }
    let mut data = Buildings {
        present: true,
        canonical: serde_json::to_vec(file).unwrap_or_default(),
        groups,
        buildings,
        order: Vec::new(),
    };
    data.order = file.buildings.iter().filter_map(|b| data.index(&b.id)).collect();
    let levels = initial_levels(world, &data, &file.initial, &mut errors);
    if !errors.is_empty() {
        return Err(errors);
    }
    world.modifiers = Arc::new(mods);
    world.buildings = Arc::new(data);
    world.building_levels = levels;
    Ok(())
}

/// `initial` の場所と施設を検証する (枠と最大レベルは [`check_initial`])。
fn initial_levels(
    world: &World,
    data: &Buildings,
    defs: &[InitialLevelsDef],
    errors: &mut Vec<String>,
) -> BTreeMap<(u16, ScopeKey), u32> {
    let mut out = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (i, def) in defs.iter().enumerate() {
        let at = format!("initial[{i}]");
        let key = match (def.state, def.province) {
            (Some(s), None) => ScopeKey::State(s),
            (None, Some(p)) => ScopeKey::Province(p),
            _ => {
                errors.push(format!("{at}: state か province のどちらか 1 つを書いてください"));
                continue;
            }
        };
        if !world.is_evaluated_entity(key) {
            errors.push(format!("{at}: 施設を置けるのは、ID 1 以上のステートと陸の県だけです"));
            continue;
        }
        if !seen.insert(key) {
            errors.push(format!("{at}: 同じ場所が重複しています"));
        }
        for (id, &level) in &def.levels {
            let Some(b) = data.index(id) else {
                errors.push(format!("{at}: 施設 `{id}` は buildings にありません"));
                continue;
            };
            if data.buildings[b].scope != key.kind() {
                errors.push(format!("{at}: 施設 `{id}` は {} に置くものです", data.buildings[b].scope.name()));
            } else if level > 0 {
                out.insert((b as u16, key), level);
            }
        }
    }
    out
}

/// 枠の式を型付けする (変数を読んだ後に呼ぶ)。誤りはまとめて返す。
pub(crate) fn link(world: &mut World) -> Result<(), Vec<String>> {
    let mut data = Buildings::clone(&world.buildings);
    let mut errors = Vec::new();
    {
        let tag = |t: &str| world.realm_by_tag(t);
        let c = Compiler {
            script: &world.script,
            tag: &tag,
        };
        for g in &mut data.groups {
            let at = format!("slot_group `{}`.slots", g.id);
            match &g.source {
                StrengthDef::Value(v) => g.slots = Amount::Value(*v),
                StrengthDef::Expr(src) => match c.compile_for_scope(src, g.scope) {
                    Ok(e) if e.ty() == ValueType::Fixed => g.slots = Amount::Expr(e),
                    Ok(e) => errors.push(format!("{at}: fixed 型の式が要りますが、`{src}` は {} 型です", e.ty())),
                    Err(e) => errors.push(format!("{at}: `{src}`: {e}")),
                },
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    world.buildings = Arc::new(data);
    Ok(())
}

/// 開始時のレベルが、最大レベルと枠に収まっているか (変数と数値の最初の評価の後に呼ぶ)。誤りはまとめて返す。
pub(crate) fn check_initial(world: &World) -> Result<(), Vec<String>> {
    let data = &world.buildings;
    let mut errors = Vec::new();
    let mut used = BTreeSet::new();
    for (&(b, key), &level) in &world.building_levels {
        let def = &data.buildings[usize::from(b)];
        if let Some(max) = def.max_level.filter(|&m| level > m) {
            errors.push(format!(
                "initial: {} の `{}` のレベル {level} が max_level {max} を超えています",
                run::place_id(key),
                def.id
            ));
        }
        if let (Some(g), Some(place)) = (def.slot_group, ModifierPlace::from_key(key)) {
            used.insert((place, g));
        }
    }
    for (place, g) in used {
        let at = format!("initial: {} の枠 `{}`", run::place_id(place.key()), data.groups[g].id);
        match world.building_slot_usage(place, g) {
            Ok(u) if u.built > u.slots => {
                errors.push(format!("{at}: レベルの合計 {} が枠の数 {} を超えています", u.built, u.slots));
            }
            Ok(_) => {}
            Err(e) => errors.push(format!("{at}: {e}")),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[cfg(test)]
#[path = "../buildings_tests.rs"]
mod tests;
