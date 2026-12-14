//! M4d: ルール部品のデータ化 (部隊の種類・地形・資源)。
//!
//! 3 つのファイルはどれも任意で、無いシナリオは M4a〜M4b-1 と同じ挙動・同じ `data_hash` になる:
//!
//! - `data/unit_types.json`: 部隊の種類。無ければ `rules` から作る 1 種類 [`DEFAULT_UNIT_TYPE_ID`]。
//! - `data/terrains.json`: 地形。`provinces.json` の `terrain` で土地に割り当てる。無い (または
//!   `terrain` を書かない) 土地の防御補正は `rules.defender_bonus`、移動の重さは 1。
//! - `data/resources.json`: 資源。先頭は常に既定の資源 [`DEFAULT_RESOURCE_ID`] (`rules` の資源の値。
//!   ファイルに `main` を書けば項目ごとに上書きできる)。2 つ目からがファイルに書いた資源。
//!
//! ```json
//! // unit_types.json
//! [
//!   { "id": "infantry", "name": "歩兵", "max_strength": 100, "speed": 3,
//!     "attack": 1, "defense": 1.2, "recruit_cost": { "main": 50 } },
//!   { "id": "cavalry", "name": "騎兵", "speed": 5, "attack": 1.3, "defense": 0.8,
//!     "recruit_cost": { "main": 40, "horses": 20 }, "reinforce_cost_per_strength": { "main": 0.5, "horses": 0.3 } }
//! ]
//! // terrains.json
//! [ { "id": "plains", "name": "平地", "defender_bonus": 1.3 },
//!   { "id": "hills", "name": "丘陵", "defender_bonus": 2.0, "move_cost": 1.5 } ]
//! // resources.json
//! [ { "id": "main", "name": "金" },
//!   { "id": "horses", "name": "馬", "initial": 20, "max": 120, "province_daily_income": 0 } ]
//! ```
//!
//! 費用 (`recruit_cost` / `reinforce_cost_per_strength`) と `realms.json` の `stockpile` は、数値なら
//! 既定の資源だけ、オブジェクトなら資源の id ごとの量。`provinces.json` の `production` は、その土地を
//! 直接支配する Realm が毎日得る資源の量 (資源の `province_daily_income` に上乗せ)。
//!
//! ## 戦闘・移動での使われ方
//!
//! - 攻撃側が与える損害 = Σ(兵力 × `attack`) × `combat_damage_rate`、防御側が与える損害 =
//!   Σ(兵力 × `defense`) × `combat_damage_rate` × 戦場の地形の `defender_bonus`。`attack` と `defense`
//!   が 1 の 1 種類だけなら M3c の式と同じ。
//! - 攻め勝つのに要る兵力は [`crate::required_attack_strength_with`] (戦闘の式から求める 1 つの関数)。
//!   地形と部隊の種類は「実効の防御補正」= `defender_bonus × 防御側の平均 defense ÷ 攻撃側の平均 attack`
//!   ([`effective_bonus`]) にまとめて渡す。
//! - 移動: 部隊は 1 tick に種類の `speed` だけ進む。地形の `move_cost` は、その土地へ入る辺のコストに
//!   掛ける (ロード時に隣接グラフへ反映するので、経路探索と移動が同じ値を使う)。
//! - 退却の閾値と補充の上限は種類の `max_strength` を基準にする。

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::fixed::Fixed;
use crate::scenario::Rules;
use crate::types::LoadError;

pub const UNIT_TYPES_FILE: &str = "data/unit_types.json";
pub const TERRAINS_FILE: &str = "data/terrains.json";
pub const RESOURCES_FILE: &str = "data/resources.json";

/// `unit_types.json` が無いときの 1 種類の id。
pub const DEFAULT_UNIT_TYPE_ID: &str = "infantry";
/// 既定の資源の id (`realm.resource.main`)。
pub const DEFAULT_RESOURCE_ID: &str = "main";

/// 種類・地形・資源の数の上限。
pub const MAX_CATALOG_ENTRIES: usize = 64;
/// `move_cost` の上限。
pub const MAX_MOVE_COST: i64 = 100;

/// 部隊の種類の添字 (`Catalog::unit_types` の位置。0 が先頭の種類)。
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct UnitTypeId(pub u16);

/// 地形の添字 (`Catalog::terrains` の位置)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TerrainId(pub u16);

/// 資源の添字 (`Catalog::resources` の位置。0 が既定の資源)。
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct ResourceId(pub u16);

impl ResourceId {
    pub const MAIN: ResourceId = ResourceId(0);
}

/// 資源の量の書き方: 数値なら既定の資源だけ、オブジェクトなら資源の id ごと。
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum AmountDef {
    Main(Fixed),
    PerResource(BTreeMap<String, Fixed>),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnitTypeDef {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    max_strength: Option<Fixed>,
    #[serde(default)]
    speed: Option<Fixed>,
    #[serde(default)]
    attack: Option<Fixed>,
    #[serde(default)]
    defense: Option<Fixed>,
    #[serde(default)]
    recruit_cost: Option<AmountDef>,
    #[serde(default)]
    recruit_initial_strength: Option<Fixed>,
    #[serde(default)]
    reinforce_cost_per_strength: Option<AmountDef>,
    #[serde(default)]
    ai_recruit_weight: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TerrainDef {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    defender_bonus: Option<Fixed>,
    #[serde(default)]
    move_cost: Option<Fixed>,
    #[serde(default)]
    color: Option<[u8; 3]>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourceDef {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    initial: Option<Fixed>,
    #[serde(default)]
    max: Option<Fixed>,
    #[serde(default)]
    base_daily_income: Option<Fixed>,
    #[serde(default)]
    province_daily_income: Option<Fixed>,
}

/// 部隊の種類 (検証済み)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitType {
    pub id: String,
    pub name: String,
    pub max_strength: Fixed,
    /// 1 tick に進む辺コスト量。
    pub speed: Fixed,
    /// 攻撃側として与える損害の倍率。
    pub attack: Fixed,
    /// 防御側として与える損害の倍率。
    pub defense: Fixed,
    /// 編成の費用 (資源の添字ごと。長さは資源の数)。
    pub recruit_cost: Vec<Fixed>,
    pub recruit_initial_strength: Fixed,
    /// 兵力 1 の補充の費用 (資源の添字ごと)。
    pub reinforce_cost: Vec<Fixed>,
    /// AI が編成の種類を選ぶときの重み (0 = AI は編成しない)。
    pub ai_recruit_weight: u32,
}

impl UnitType {
    /// 退却の閾値の兵力 (`max_strength × retreat_threshold`)。
    pub fn retreat_strength(&self, rules: &Rules) -> Fixed {
        self.max_strength * rules.retreat_threshold()
    }
}

/// 地形 (検証済み)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Terrain {
    pub id: String,
    pub name: String,
    pub defender_bonus: Fixed,
    pub move_cost: Fixed,
    pub color: Option<[u8; 3]>,
}

/// 資源 (検証済み)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resource {
    pub id: String,
    pub name: String,
    pub initial: Fixed,
    pub max: Option<Fixed>,
    pub base_daily_income: Fixed,
    pub province_daily_income: Fixed,
}

/// ルール部品の表 (静的データ)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    pub unit_types: Vec<UnitType>,
    pub terrains: Vec<Terrain>,
    pub resources: Vec<Resource>,
    /// `unit_types.json` があったか (`data_hash` の対象にするか)。
    pub unit_types_declared: bool,
    /// `terrains.json` があったか。
    pub terrains_declared: bool,
    /// `resources.json` があったか。
    pub resources_declared: bool,
}

impl Default for Catalog {
    fn default() -> Self {
        Self::from_rules(&Rules::default(), None)
    }
}

/// 名前 `[a-z][a-z0-9_]{0,31}` (AI プロファイル名と同じ規則)。
pub fn is_valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

fn err(file: &str, reason: impl Into<String>) -> LoadError {
    LoadError::Catalog {
        file: file.to_string(),
        reason: reason.into(),
    }
}

impl Catalog {
    /// ファイルが 1 つも無いときの表 (`rules` から作る 1 種類・地形なし・資源 1 種)。
    pub fn from_rules(rules: &Rules, label: Option<&str>) -> Self {
        Self {
            unit_types: vec![default_unit_type(rules, 1)],
            terrains: Vec::new(),
            resources: vec![main_resource(rules, label)],
            unit_types_declared: false,
            terrains_declared: false,
            resources_declared: false,
        }
    }

    /// 3 つの任意ファイルを読んで検証する。`resource_label` は既定の資源の表示名
    /// (`scenario.json` の `labels.resource`)。
    pub fn load(dir: &Path, rules: &Rules, resource_label: Option<&str>) -> Result<Self, LoadError> {
        let resources = crate::loader::read_optional_json_pub::<Vec<ResourceDef>>(
            &dir.join(RESOURCES_FILE),
        )?;
        let terrains =
            crate::loader::read_optional_json_pub::<Vec<TerrainDef>>(&dir.join(TERRAINS_FILE))?;
        let unit_types =
            crate::loader::read_optional_json_pub::<Vec<UnitTypeDef>>(&dir.join(UNIT_TYPES_FILE))?;
        Self::build(rules, resource_label, resources, terrains, unit_types)
    }

    fn build(
        rules: &Rules,
        resource_label: Option<&str>,
        resources: Option<Vec<ResourceDef>>,
        terrains: Option<Vec<TerrainDef>>,
        unit_types: Option<Vec<UnitTypeDef>>,
    ) -> Result<Self, LoadError> {
        let mut cat = Self::from_rules(rules, resource_label);

        // --- 資源 ---
        if let Some(defs) = resources {
            cat.resources_declared = true;
            let f = RESOURCES_FILE;
            let mut seen = std::collections::BTreeSet::new();
            for def in defs {
                if !is_valid_id(&def.id) {
                    return Err(err(f, format!("id `{}` は [a-z][a-z0-9_]{{0,31}} にしてください", def.id)));
                }
                if !seen.insert(def.id.clone()) {
                    return Err(err(f, format!("id `{}` が重複しています", def.id)));
                }
                for (key, v) in [
                    ("initial", def.initial),
                    ("max", def.max),
                    ("base_daily_income", def.base_daily_income),
                    ("province_daily_income", def.province_daily_income),
                ] {
                    if v.is_some_and(|v| v < Fixed::ZERO) {
                        return Err(err(f, format!("`{}` の {key} は 0 以上にしてください", def.id)));
                    }
                }
                let r = if def.id == DEFAULT_RESOURCE_ID {
                    &mut cat.resources[0]
                } else {
                    if cat.resources.len() >= MAX_CATALOG_ENTRIES {
                        return Err(err(f, format!("資源は {MAX_CATALOG_ENTRIES} 種類までです")));
                    }
                    cat.resources.push(Resource {
                        id: def.id.clone(),
                        name: def.id.clone(),
                        initial: Fixed::ZERO,
                        max: None,
                        base_daily_income: Fixed::ZERO,
                        province_daily_income: Fixed::ZERO,
                    });
                    cat.resources.last_mut().expect("just pushed")
                };
                if let Some(n) = def.name {
                    r.name = n;
                }
                if let Some(v) = def.initial {
                    r.initial = v;
                }
                if def.max.is_some() {
                    r.max = def.max;
                }
                if let Some(v) = def.base_daily_income {
                    r.base_daily_income = v;
                }
                if let Some(v) = def.province_daily_income {
                    r.province_daily_income = v;
                }
                if let Some(max) = r.max {
                    if r.initial > max {
                        return Err(err(f, format!("`{}` の initial は max 以下にしてください", def.id)));
                    }
                }
            }
        }
        let n_res = cat.resources.len();

        // --- 地形 ---
        if let Some(defs) = terrains {
            cat.terrains_declared = true;
            let f = TERRAINS_FILE;
            if defs.len() > MAX_CATALOG_ENTRIES {
                return Err(err(f, format!("地形は {MAX_CATALOG_ENTRIES} 種類までです")));
            }
            for def in defs {
                if !is_valid_id(&def.id) {
                    return Err(err(f, format!("id `{}` は [a-z][a-z0-9_]{{0,31}} にしてください", def.id)));
                }
                if cat.terrains.iter().any(|t| t.id == def.id) {
                    return Err(err(f, format!("id `{}` が重複しています", def.id)));
                }
                let bonus = def.defender_bonus.unwrap_or_else(|| rules.defender_bonus());
                if bonus < Fixed::ZERO {
                    return Err(err(f, format!("`{}` の defender_bonus は 0 以上にしてください", def.id)));
                }
                let mc = def.move_cost.unwrap_or(Fixed::ONE);
                if mc <= Fixed::ZERO || mc > Fixed::from_int(MAX_MOVE_COST) {
                    return Err(err(
                        f,
                        format!("`{}` の move_cost は 0 より大きく {MAX_MOVE_COST} 以下にしてください", def.id),
                    ));
                }
                cat.terrains.push(Terrain {
                    name: def.name.unwrap_or_else(|| def.id.clone()),
                    id: def.id,
                    defender_bonus: bonus,
                    move_cost: mc,
                    color: def.color,
                });
            }
        }

        // --- 部隊の種類 ---
        if let Some(defs) = unit_types {
            cat.unit_types_declared = true;
            let f = UNIT_TYPES_FILE;
            if defs.is_empty() {
                return Err(err(f, "部隊の種類を 1 つ以上書いてください"));
            }
            if defs.len() > MAX_CATALOG_ENTRIES {
                return Err(err(f, format!("部隊の種類は {MAX_CATALOG_ENTRIES} 種類までです")));
            }
            let mut types = Vec::with_capacity(defs.len());
            for def in defs {
                if !is_valid_id(&def.id) {
                    return Err(err(f, format!("id `{}` は [a-z][a-z0-9_]{{0,31}} にしてください", def.id)));
                }
                if types.iter().any(|t: &UnitType| t.id == def.id) {
                    return Err(err(f, format!("id `{}` が重複しています", def.id)));
                }
                let base = default_unit_type(rules, n_res);
                let max = def.max_strength.unwrap_or(base.max_strength);
                if max <= Fixed::ZERO {
                    return Err(err(f, format!("`{}` の max_strength は正の値にしてください", def.id)));
                }
                let speed = def.speed.unwrap_or(base.speed);
                if speed <= Fixed::ZERO {
                    return Err(err(f, format!("`{}` の speed は正の値にしてください", def.id)));
                }
                let attack = def.attack.unwrap_or(Fixed::ONE);
                let defense = def.defense.unwrap_or(Fixed::ONE);
                if attack <= Fixed::ZERO || defense <= Fixed::ZERO {
                    return Err(err(f, format!("`{}` の attack と defense は正の値にしてください", def.id)));
                }
                let initial = match def.recruit_initial_strength {
                    Some(v) => v,
                    None => rules
                        .recruit_initial_strength
                        .map_or(max, |v| v.min(max)),
                };
                if initial <= Fixed::ZERO || initial > max {
                    return Err(err(
                        f,
                        format!("`{}` の recruit_initial_strength は 0 より大きく max_strength 以下にしてください", def.id),
                    ));
                }
                let recruit_cost = match def.recruit_cost {
                    Some(a) => resolve_amounts(&cat.resources, a, f, &def.id, "recruit_cost")?,
                    None => base.recruit_cost.clone(),
                };
                let reinforce_cost = match def.reinforce_cost_per_strength {
                    Some(a) => {
                        resolve_amounts(&cat.resources, a, f, &def.id, "reinforce_cost_per_strength")?
                    }
                    None => base.reinforce_cost.clone(),
                };
                let weight = def.ai_recruit_weight.unwrap_or(1);
                if weight > 1000 {
                    return Err(err(f, format!("`{}` の ai_recruit_weight は 0..=1000 にしてください", def.id)));
                }
                types.push(UnitType {
                    name: def.name.unwrap_or_else(|| def.id.clone()),
                    id: def.id,
                    max_strength: max,
                    speed,
                    attack,
                    defense,
                    recruit_cost,
                    recruit_initial_strength: initial,
                    reinforce_cost,
                    ai_recruit_weight: weight,
                });
            }
            cat.unit_types = types;
        } else {
            cat.unit_types = vec![default_unit_type(rules, n_res)];
        }
        Ok(cat)
    }

    /// 部隊の種類が 1 つで `attack` も `defense` も 1 (戦闘の式が M3c と同じ) か。
    pub fn uniform_types(&self) -> bool {
        self.unit_types.len() == 1
            && self.unit_types[0].attack == Fixed::ONE
            && self.unit_types[0].defense == Fixed::ONE
    }

    pub fn unit_type(&self, id: UnitTypeId) -> &UnitType {
        self.unit_types
            .get(usize::from(id.0))
            .unwrap_or(&self.unit_types[0])
    }

    pub fn unit_type_by_id(&self, id: &str) -> Option<UnitTypeId> {
        self.unit_types
            .iter()
            .position(|t| t.id == id)
            .map(|i| UnitTypeId(i as u16))
    }

    pub fn terrain(&self, id: TerrainId) -> Option<&Terrain> {
        self.terrains.get(usize::from(id.0))
    }

    pub fn terrain_by_id(&self, id: &str) -> Option<TerrainId> {
        self.terrains
            .iter()
            .position(|t| t.id == id)
            .map(|i| TerrainId(i as u16))
    }

    pub fn resource(&self, id: ResourceId) -> Option<&Resource> {
        self.resources.get(usize::from(id.0))
    }

    pub fn resource_by_id(&self, id: &str) -> Option<ResourceId> {
        self.resources
            .iter()
            .position(|r| r.id == id)
            .map(|i| ResourceId(i as u16))
    }

    /// 資源の量の書き方を資源の添字ごとの列にする (検証つき)。
    pub fn resolve_amounts(&self, a: AmountDef, file: &str, owner: &str, key: &str) -> Result<Vec<Fixed>, LoadError> {
        resolve_amounts(&self.resources, a, file, owner, key)
    }

    /// `data_hash` 用の正規のバイト列 (宣言されたファイルの分だけ。解決済みの値を書く)。
    pub(crate) fn canonical_bytes(&self) -> Option<Vec<u8>> {
        if !(self.unit_types_declared || self.terrains_declared || self.resources_declared) {
            return None;
        }
        fn s(out: &mut Vec<u8>, v: &str) {
            out.extend_from_slice(&(v.len() as u64).to_le_bytes());
            out.extend_from_slice(v.as_bytes());
        }
        fn fx(out: &mut Vec<u8>, v: Fixed) {
            out.extend_from_slice(&v.raw().to_le_bytes());
        }
        let mut out = Vec::new();
        if self.resources_declared {
            s(&mut out, "resources");
            out.extend_from_slice(&(self.resources.len() as u64).to_le_bytes());
            for r in &self.resources {
                s(&mut out, &r.id);
                s(&mut out, &r.name);
                fx(&mut out, r.initial);
                match r.max {
                    Some(m) => {
                        out.push(1);
                        fx(&mut out, m);
                    }
                    None => out.push(0),
                }
                fx(&mut out, r.base_daily_income);
                fx(&mut out, r.province_daily_income);
            }
        }
        if self.terrains_declared {
            s(&mut out, "terrains");
            out.extend_from_slice(&(self.terrains.len() as u64).to_le_bytes());
            for t in &self.terrains {
                s(&mut out, &t.id);
                s(&mut out, &t.name);
                fx(&mut out, t.defender_bonus);
                fx(&mut out, t.move_cost);
                match t.color {
                    Some(c) => {
                        out.push(1);
                        out.extend_from_slice(&c);
                    }
                    None => out.push(0),
                }
            }
        }
        if self.unit_types_declared {
            s(&mut out, "unit_types");
            out.extend_from_slice(&(self.unit_types.len() as u64).to_le_bytes());
            for t in &self.unit_types {
                s(&mut out, &t.id);
                s(&mut out, &t.name);
                for v in [t.max_strength, t.speed, t.attack, t.defense, t.recruit_initial_strength] {
                    fx(&mut out, v);
                }
                for list in [&t.recruit_cost, &t.reinforce_cost] {
                    out.extend_from_slice(&(list.len() as u64).to_le_bytes());
                    for &v in list.iter() {
                        fx(&mut out, v);
                    }
                }
                out.extend_from_slice(&t.ai_recruit_weight.to_le_bytes());
            }
        }
        Some(out)
    }
}

fn resolve_amounts(
    resources: &[Resource],
    a: AmountDef,
    file: &str,
    owner: &str,
    key: &str,
) -> Result<Vec<Fixed>, LoadError> {
    let mut out = vec![Fixed::ZERO; resources.len()];
    match a {
        AmountDef::Main(v) => out[0] = v,
        AmountDef::PerResource(map) => {
            for (id, v) in map {
                let Some(i) = resources.iter().position(|r| r.id == id) else {
                    return Err(err(file, format!("`{owner}` の {key} の資源 `{id}` は resources.json にありません")));
                };
                out[i] = v;
            }
        }
    }
    if out.iter().any(|v| *v < Fixed::ZERO) {
        return Err(err(file, format!("`{owner}` の {key} は 0 以上にしてください")));
    }
    Ok(out)
}

fn default_unit_type(rules: &Rules, n_res: usize) -> UnitType {
    let mut recruit_cost = vec![Fixed::ZERO; n_res.max(1)];
    recruit_cost[0] = rules.recruit_cost();
    let mut reinforce_cost = vec![Fixed::ZERO; n_res.max(1)];
    reinforce_cost[0] = rules.reinforce_cost_per_strength();
    UnitType {
        id: DEFAULT_UNIT_TYPE_ID.to_string(),
        name: DEFAULT_UNIT_TYPE_ID.to_string(),
        max_strength: rules.unit_max_strength(),
        speed: rules.unit_speed(),
        attack: Fixed::ONE,
        defense: Fixed::ONE,
        recruit_cost,
        recruit_initial_strength: rules.recruit_initial_strength(),
        reinforce_cost,
        ai_recruit_weight: 1,
    }
}

fn main_resource(rules: &Rules, label: Option<&str>) -> Resource {
    Resource {
        id: DEFAULT_RESOURCE_ID.to_string(),
        name: label.unwrap_or(DEFAULT_RESOURCE_ID).to_string(),
        initial: rules.initial_stockpile(),
        max: rules.max_stockpile,
        base_daily_income: rules.base_daily_income(),
        province_daily_income: rules.province_daily_income(),
    }
}

/// 実効の防御補正 (`terrain_bonus × defense ÷ attack`)。`attack` が 0 以下なら `None`。
pub fn effective_bonus(terrain_bonus: Fixed, defense: Fixed, attack: Fixed) -> Option<Fixed> {
    if attack <= Fixed::ZERO {
        return None;
    }
    (terrain_bonus * defense).checked_div(attack)
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
