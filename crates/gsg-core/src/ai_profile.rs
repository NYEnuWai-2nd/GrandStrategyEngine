//! M4b-1: AI プロファイル (`scenario.json` の `ai_profiles` と `realms.json` の `ai_profile`)。
//!
//! NPC AI ([`crate::ai`]) の調整値を陣営ごとに変えるための **固定値だけ** の定義。条件で切り替わる
//! 戦略 (M4b-2 の Trigger) はまだ持たない。プロファイルを 1 つも書かないシナリオでは、すべての
//! Realm が `rules.ai_*` と既定の定数から作った [`AiProfile::from_rules`] を使うので、挙動も
//! `data_hash` も M4a のまま。
//!
//! ```json
//! "ai_profiles": {
//!   "aggressive": { "war_margin": "1.1", "attack_margin": "1.0",
//!                   "priorities": { "attack": 1, "garrison": 6 } },
//!   "turtle":     { "declare_war": false, "reserve_stockpile": 40, "max_strength_per_front": 4 }
//! }
//! ```
//!
//! ```json
//! { "tag": "KYU", "name": "九州", "color": [200, 60, 60], "ai": true, "ai_profile": "aggressive" }
//! ```
//!
//! 値は `rules.ai_*` (無ければ既定値) → `ai_profiles.default` (あれば) → Realm に割り当てた
//! プロファイルの順に重ね、後のものが指定した項目だけを上書きする。`default` は `ai_profile` を書かない
//! Realm にも効く。プロファイルを使うのは、その日に判断する最上位の Realm に書かれたものだけ
//! (属国の `ai_profile` は、独立したときに効く)。
//! プロファイルは静的データで、定義と割り当ては指定があるときだけ `data_hash` の対象。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::fixed::Fixed;
use crate::scenario::Rules;
use crate::types::LoadError;

/// `max_strength_per_front` の既定値 (編成で目指す総兵力の上限 = 前線の土地 1 つあたり兵力上限のこの倍)。
pub const DEFAULT_AI_MAX_STRENGTH_PER_FRONT: u32 = 3;
/// `assign_rounds` の既定値 (部隊運用の割り当ての最大回数)。
pub const DEFAULT_AI_ASSIGN_ROUNDS: u32 = 4;
/// 優先度の段階の上限 (`priorities.*` は 0..=この値)。
pub const MAX_AI_PRIORITY: u32 = 16;
/// `assign_rounds` の上限。
pub const MAX_AI_ASSIGN_ROUNDS: u32 = 16;
/// `max_strength_per_front` の上限。
pub const MAX_AI_STRENGTH_PER_FRONT: u32 = 100;

/// 部隊運用の目標の優先度の段階 (小さいほど優先。距離に `段階 × 平均辺コスト` を足す)。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct AiPriorities {
    /// 自陣営の土地での防御戦闘への増援。
    pub defend_battle: u64,
    /// 敵が隣にいる前線の土地の守り。
    pub defend_threat: u64,
    /// 進行中の攻撃戦闘への増援。
    pub attack_battle: u64,
    /// 敵のいない隣接敵地の占領。
    pub capture_empty: u64,
    /// 勝算のある隣接敵地への攻撃。
    pub attack: u64,
    /// 前線 (平時は国境) の駐屯。
    pub garrison: u64,
}

impl Default for AiPriorities {
    fn default() -> Self {
        Self {
            defend_battle: 0,
            defend_threat: 1,
            attack_battle: 1,
            capture_empty: 1,
            attack: 2,
            garrison: 4,
        }
    }
}

/// `priorities` の生表現 (省略した段階は既定値)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiPrioritiesDef {
    pub defend_battle: Option<u32>,
    pub defend_threat: Option<u32>,
    pub attack_battle: Option<u32>,
    pub capture_empty: Option<u32>,
    pub attack: Option<u32>,
    pub garrison: Option<u32>,
}

impl AiPrioritiesDef {
    fn entries(&self) -> [(&'static str, Option<u32>); 6] {
        [
            ("defend_battle", self.defend_battle),
            ("defend_threat", self.defend_threat),
            ("attack_battle", self.attack_battle),
            ("capture_empty", self.capture_empty),
            ("attack", self.attack),
            ("garrison", self.garrison),
        ]
    }
}

/// `ai_profiles.<name>` の生表現。すべて任意で、省略は `rules.ai_*` か既定値。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiProfileDef {
    /// 宣戦するか (省略時は `rules.ai_declare_war`)。
    pub declare_war: Option<bool>,
    /// 編成するか (省略時は `true`)。
    pub recruit: Option<bool>,
    /// 宣戦の閾値 = 相手の総兵力に対する必要兵力に掛ける余裕の倍率 (正。省略時は `rules.ai_war_strength_ratio`)。
    pub war_margin: Option<Fixed>,
    /// 攻撃に集める兵力 = 必要兵力に掛ける余裕の倍率 (正。省略時は `rules.ai_attack_ratio`)。
    pub attack_margin: Option<Fixed>,
    /// 編成のときに残す資源 (0 以上。省略時は `rules.ai_reserve_stockpile`)。
    pub reserve_stockpile: Option<Fixed>,
    /// 平時の編成の上限 = 前線の土地 1 つあたり兵力上限のこの倍 (1..=100。省略時は 3)。
    pub max_strength_per_front: Option<u32>,
    /// 部隊運用の割り当ての最大回数 (1..=16。省略時は 4)。
    pub assign_rounds: Option<u32>,
    /// 目標の優先度の段階 (各 0..=16)。
    pub priorities: AiPrioritiesDef,
}

/// すべての Realm の土台になるプロファイルの名前。
pub const DEFAULT_PROFILE_NAME: &str = "default";

/// 解決済みの AI の調整値 (判断ごとに [`AiProfile::resolve`] で作る)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiProfile {
    /// Realm に割り当てたプロファイル名 (`None` = 割り当て無し。`default` があればそれを重ねてある)。
    pub name: Option<String>,
    pub declare_war: bool,
    pub recruit: bool,
    pub war_margin: Fixed,
    pub attack_margin: Fixed,
    pub reserve_stockpile: Fixed,
    pub max_strength_per_front: i64,
    pub assign_rounds: usize,
    pub priorities: AiPriorities,
}

impl AiProfile {
    /// `rules.ai_*` と既定値だけの調整値 (プロファイルが無い Realm)。M4a の挙動と同じ。
    pub fn from_rules(rules: &Rules) -> Self {
        Self {
            name: None,
            declare_war: rules.ai_declare_war(),
            recruit: true,
            war_margin: rules.ai_war_strength_ratio(),
            attack_margin: rules.ai_attack_ratio(),
            reserve_stockpile: rules.ai_reserve_stockpile(),
            max_strength_per_front: i64::from(DEFAULT_AI_MAX_STRENGTH_PER_FRONT),
            assign_rounds: DEFAULT_AI_ASSIGN_ROUNDS as usize,
            priorities: AiPriorities::default(),
        }
    }

    /// `rules` の上に `profiles` の `default` (あれば) と `name` のプロファイル (検証済み) を重ねる。
    pub fn resolve(rules: &Rules, profiles: &BTreeMap<String, AiProfileDef>, name: Option<&str>) -> Self {
        let mut p = Self::from_rules(rules);
        if let Some(def) = profiles.get(DEFAULT_PROFILE_NAME) {
            p.overlay(def);
        }
        if let Some(name) = name {
            if let Some(def) = profiles.get(name) {
                p.overlay(def);
            }
            p.name = Some(name.to_string());
        }
        p
    }

    /// `def` の指定された項目だけを上書きする。
    fn overlay(&mut self, def: &AiProfileDef) {
        let p = self;
        if let Some(v) = def.declare_war {
            p.declare_war = v;
        }
        if let Some(v) = def.recruit {
            p.recruit = v;
        }
        if let Some(v) = def.war_margin {
            p.war_margin = v;
        }
        if let Some(v) = def.attack_margin {
            p.attack_margin = v;
        }
        if let Some(v) = def.reserve_stockpile {
            p.reserve_stockpile = v;
        }
        if let Some(v) = def.max_strength_per_front {
            p.max_strength_per_front = i64::from(v);
        }
        if let Some(v) = def.assign_rounds {
            p.assign_rounds = v as usize;
        }
        let pr = &def.priorities;
        let slots: [(&mut u64, Option<u32>); 6] = [
            (&mut p.priorities.defend_battle, pr.defend_battle),
            (&mut p.priorities.defend_threat, pr.defend_threat),
            (&mut p.priorities.attack_battle, pr.attack_battle),
            (&mut p.priorities.capture_empty, pr.capture_empty),
            (&mut p.priorities.attack, pr.attack),
            (&mut p.priorities.garrison, pr.garrison),
        ];
        for (slot, value) in slots {
            if let Some(v) = value {
                *slot = u64::from(v);
            }
        }
    }
}

fn invalid(profile: &str, reason: impl Into<String>) -> LoadError {
    LoadError::InvalidAiProfile {
        profile: profile.to_string(),
        reason: reason.into(),
    }
}

/// プロファイル名: 1..=32 文字の `[a-z0-9_]`、先頭は英小文字。
pub fn is_valid_profile_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && name.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// `ai_profiles` の値の範囲を検証する (最初の誤りで失敗)。
pub(crate) fn validate_profiles(profiles: &BTreeMap<String, AiProfileDef>) -> Result<(), LoadError> {
    for (name, def) in profiles {
        if !is_valid_profile_name(name) {
            return Err(invalid(
                name,
                "名前は英小文字で始まる 32 文字以内の [a-z0-9_] / name must match [a-z][a-z0-9_]{0,31}",
            ));
        }
        for (key, value) in [
            ("war_margin", def.war_margin),
            ("attack_margin", def.attack_margin),
        ] {
            if let Some(v) = value {
                if v <= Fixed::ZERO {
                    return Err(invalid(name, format!("{key} {v} は正の値が必要です / must be positive")));
                }
            }
        }
        if let Some(v) = def.reserve_stockpile {
            if v < Fixed::ZERO {
                return Err(invalid(name, format!("reserve_stockpile {v} は 0 以上 / must be >= 0")));
            }
        }
        if let Some(v) = def.max_strength_per_front {
            if v == 0 || v > MAX_AI_STRENGTH_PER_FRONT {
                return Err(invalid(
                    name,
                    format!("max_strength_per_front {v} は 1..={MAX_AI_STRENGTH_PER_FRONT} / out of range"),
                ));
            }
        }
        if let Some(v) = def.assign_rounds {
            if v == 0 || v > MAX_AI_ASSIGN_ROUNDS {
                return Err(invalid(
                    name,
                    format!("assign_rounds {v} は 1..={MAX_AI_ASSIGN_ROUNDS} / out of range"),
                ));
            }
        }
        for (key, value) in def.priorities.entries() {
            if let Some(v) = value {
                if v > MAX_AI_PRIORITY {
                    return Err(invalid(
                        name,
                        format!("priorities.{key} {v} は 0..={MAX_AI_PRIORITY} / out of range"),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// `data_hash` 用の正規化したバイト列 (名前順。指定された項目だけ)。
pub(crate) fn canonical_bytes(profiles: &BTreeMap<String, AiProfileDef>) -> Vec<u8> {
    fn put_str(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    let mut out = Vec::new();
    out.extend_from_slice(&(profiles.len() as u64).to_le_bytes());
    for (name, def) in profiles {
        put_str(&mut out, name);
        for (key, value) in [("declare_war", def.declare_war), ("recruit", def.recruit)] {
            if let Some(v) = value {
                put_str(&mut out, key);
                out.push(u8::from(v));
            }
        }
        for (key, value) in [
            ("war_margin", def.war_margin),
            ("attack_margin", def.attack_margin),
            ("reserve_stockpile", def.reserve_stockpile),
        ] {
            if let Some(v) = value {
                put_str(&mut out, key);
                out.extend_from_slice(&v.raw().to_le_bytes());
            }
        }
        let ints = [
            ("max_strength_per_front", def.max_strength_per_front),
            ("assign_rounds", def.assign_rounds),
        ];
        for (key, value) in ints.into_iter().chain(def.priorities.entries()) {
            if let Some(v) = value {
                put_str(&mut out, key);
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out.push(0xff);
    }
    out
}
