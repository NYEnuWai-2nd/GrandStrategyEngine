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
//!
//! # 州タグの重み (M5a Step 3)
//! `province_tags` に州タグ (`provinces.json` の `tags`) ごとの重みを書くと、AI はそのタグの州を
//! 守る・取る目標を優先する。タグの意味 (首都など) は Rust に持たず、重みもデータで決める。
//!
//! ```json
//! "default": { "province_tags": {
//!   "capital":    { "attack": 1, "defend": 1, "garrison": "1.0" },
//!   "metropolis": { "attack": 1 } } }
//! ```
//!
//! - `attack` (0..=16): 敵の支配するそのタグの州への目標 (攻撃・攻撃戦闘への増援・空き地の占領) の
//!   優先度の段階をこの数だけ上げる (段階から引く。0 で止まる)。
//! - `defend` (0..=16): 自陣営の支配するそのタグの州の目標 (防衛戦闘・脅威への守り・駐屯) の段階を上げる。
//! - `garrison` (0..=10): 前線 (平時は国境) にあるそのタグの州の駐屯に、兵力上限のこの倍を求める
//!   (通常の駐屯の値より大きいときだけ)。
//!
//! 州が複数のタグを持つときは `attack` / `defend` を足し、`garrison` は大きい方を使う。
//! `default` と Realm のプロファイルはタグごと・項目ごとに重ねる。タグの重みを書かないシナリオの判断は変わらない。
//!
//! # 宣戦の閾値の揺らぎ (M5a Step 4)
//! `war_margin_jitter` (0..=1、既定 0) を書くと、対局ごとに陣営ごとの `u ∈ [-1, 1]` を乱数で 1 回引き、
//! 宣戦の閾値を `war_margin × (1 + war_margin_jitter × u)` にする ([`crate::ai`] の「宣戦の閾値の揺らぎ」)。
//!
//! # 勝利点の重み (M5a Step 4)
//! `victory_points` に勝利点 1 あたりの段階 (0..=16 の小数) を書くと、`provinces.json` の
//! `victory_points` の高い州の目標の段階を上げる: 段階を上げる数 = `floor(州の VP × 重み)` (16 で止める)。
//!
//! ```json
//! "default": { "victory_points": { "attack": "0.2", "defend": "0.1" } }
//! ```
//!
//! 州タグの重みと二重に効かないように、`attack` / `defend` のそれぞれで **州タグの重みの合計と VP の重みの
//! 大きい方** を使う (首都タグと VP 10 を持つ州が両方の分だけ上がることはない)。書かないシナリオの判断は変わらない。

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

/// M5a Step 3: `province_tags.<tag>` の生表現 (モジュール説明の「州タグの重み」)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiTagWeightDef {
    pub attack: Option<u32>,
    pub defend: Option<u32>,
    pub garrison: Option<Fixed>,
}

/// 解決済みの州タグの重み。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AiTagWeight {
    /// 敵の支配するそのタグの州への目標の段階を上げる数。
    pub attack: u64,
    /// 自陣営の支配するそのタグの州の目標の段階を上げる数。
    pub defend: u64,
    /// 前線のそのタグの州の駐屯に求める兵力 (兵力上限の倍率。0 = 通常どおり)。
    pub garrison: Fixed,
}

/// M5a Step 4: `victory_points` の生表現 (勝利点 1 あたりの段階)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiVpWeightDef {
    pub attack: Option<Fixed>,
    pub defend: Option<Fixed>,
}

/// M5a Step 4: 解決済みの勝利点の重み (勝利点 1 あたりの段階。0 = 見ない)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AiVpWeight {
    pub attack: Fixed,
    pub defend: Fixed,
}

impl AiVpWeight {
    pub fn is_zero(&self) -> bool {
        self.attack == Fixed::ZERO && self.defend == Fixed::ZERO
    }

    /// 勝利点 `vp` の州で段階を上げる数 (`floor(vp × 重み)`、[`MAX_AI_PRIORITY`] で止める)。
    pub fn steps(weight: Fixed, vp: u32) -> u64 {
        if weight <= Fixed::ZERO || vp == 0 {
            return 0;
        }
        let steps = weight.mul_int(i64::from(vp)).floor_int();
        steps.clamp(0, i64::from(MAX_AI_PRIORITY)) as u64
    }
}

/// `victory_points.attack` / `defend` の上限 (勝利点 1 あたりの段階)。
pub const MAX_AI_VP_WEIGHT: i64 = 16;

/// `province_tags.<tag>.garrison` の上限。
pub const MAX_AI_TAG_GARRISON: i64 = 10;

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
    /// M5a Step 4: 宣戦の閾値の揺らぎ (0..=1。省略時は 0 = 揺らがない)。対局ごとに陣営ごとの
    /// `u ∈ [-1, 1]` を乱数で 1 回引き、`war_margin × (1 + war_margin_jitter × u)` を閾値にする。
    pub war_margin_jitter: Option<Fixed>,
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
    /// M5a Step 3: 州タグ → 重み (書かなければ出力にも出ない)。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub province_tags: BTreeMap<String, AiTagWeightDef>,
    /// M5a Step 4: 勝利点の重み (書かなければ出力にも出ない)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub victory_points: Option<AiVpWeightDef>,
}

fn is_zero_fixed(v: &Fixed) -> bool {
    *v == Fixed::ZERO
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
    /// M5a Step 4: 宣戦の閾値の揺らぎ (0 = 揺らがない)。
    #[serde(skip_serializing_if = "is_zero_fixed")]
    pub war_margin_jitter: Fixed,
    pub attack_margin: Fixed,
    pub reserve_stockpile: Fixed,
    pub max_strength_per_front: i64,
    pub assign_rounds: usize,
    pub priorities: AiPriorities,
    /// M5a Step 3: 州タグ → 重み (タグ名昇順。空なら州タグを見ない)。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tag_weights: BTreeMap<String, AiTagWeight>,
    /// M5a Step 4: 勝利点の重み (0 なら勝利点を見ない)。
    #[serde(skip_serializing_if = "AiVpWeight::is_zero")]
    pub vp_weight: AiVpWeight,
}

impl AiProfile {
    /// `rules.ai_*` と既定値だけの調整値 (プロファイルが無い Realm)。M4a の挙動と同じ。
    pub fn from_rules(rules: &Rules) -> Self {
        Self {
            name: None,
            declare_war: rules.ai_declare_war(),
            recruit: true,
            war_margin: rules.ai_war_strength_ratio(),
            war_margin_jitter: Fixed::ZERO,
            attack_margin: rules.ai_attack_ratio(),
            reserve_stockpile: rules.ai_reserve_stockpile(),
            max_strength_per_front: i64::from(DEFAULT_AI_MAX_STRENGTH_PER_FRONT),
            assign_rounds: DEFAULT_AI_ASSIGN_ROUNDS as usize,
            priorities: AiPriorities::default(),
            tag_weights: BTreeMap::new(),
            vp_weight: AiVpWeight::default(),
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
        if let Some(v) = def.war_margin_jitter {
            p.war_margin_jitter = v;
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
        for (tag, w) in &def.province_tags {
            let slot = p.tag_weights.entry(tag.clone()).or_default();
            if let Some(v) = w.attack {
                slot.attack = u64::from(v);
            }
            if let Some(v) = w.defend {
                slot.defend = u64::from(v);
            }
            if let Some(v) = w.garrison {
                slot.garrison = v;
            }
        }
        if let Some(vp) = &def.victory_points {
            if let Some(v) = vp.attack {
                p.vp_weight.attack = v;
            }
            if let Some(v) = vp.defend {
                p.vp_weight.defend = v;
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
        if let Some(v) = def.war_margin_jitter {
            if v < Fixed::ZERO || v > Fixed::ONE {
                return Err(invalid(name, format!("war_margin_jitter {v} は 0..=1 / out of range")));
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
        for (tag, w) in &def.province_tags {
            if !crate::catalog::is_valid_id(tag) {
                return Err(invalid(name, format!("province_tags.{tag}: タグ名が不正です / invalid tag")));
            }
            for (key, value) in [("attack", w.attack), ("defend", w.defend)] {
                if let Some(v) = value {
                    if v > MAX_AI_PRIORITY {
                        return Err(invalid(
                            name,
                            format!("province_tags.{tag}.{key} {v} は 0..={MAX_AI_PRIORITY} / out of range"),
                        ));
                    }
                }
            }
            if let Some(v) = w.garrison {
                if v < Fixed::ZERO || v > Fixed::from_int(MAX_AI_TAG_GARRISON) {
                    return Err(invalid(
                        name,
                        format!("province_tags.{tag}.garrison {v} は 0..={MAX_AI_TAG_GARRISON} / out of range"),
                    ));
                }
            }
        }
        if let Some(vp) = &def.victory_points {
            for (key, value) in [("attack", vp.attack), ("defend", vp.defend)] {
                if let Some(v) = value {
                    if v < Fixed::ZERO || v > Fixed::from_int(MAX_AI_VP_WEIGHT) {
                        return Err(invalid(
                            name,
                            format!("victory_points.{key} {v} は 0..={MAX_AI_VP_WEIGHT} / out of range"),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

/// M5a Step 3: `province_tags` のタグが `provinces.json` のどこかの州にあるか (ロードの州タグの後)。
pub(crate) fn check_profile_tags(
    profiles: &BTreeMap<String, AiProfileDef>,
    tag_names: &[String],
) -> Result<(), LoadError> {
    for (name, def) in profiles {
        for tag in def.province_tags.keys() {
            if !tag_names.iter().any(|t| t == tag) {
                return Err(invalid(
                    name,
                    format!("province_tags.{tag}: タグ `{tag}` を持つ州が provinces.json にありません / unknown province tag"),
                ));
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
        // M5a Step 3: 書かれたときだけ足す (既存のシナリオの data_hash を変えない)。
        if !def.province_tags.is_empty() {
            put_str(&mut out, "province_tags");
            out.extend_from_slice(&(def.province_tags.len() as u64).to_le_bytes());
            for (tag, w) in &def.province_tags {
                put_str(&mut out, tag);
                for (key, value) in [("attack", w.attack), ("defend", w.defend)] {
                    if let Some(v) = value {
                        put_str(&mut out, key);
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
                if let Some(v) = w.garrison {
                    put_str(&mut out, "garrison");
                    out.extend_from_slice(&v.raw().to_le_bytes());
                }
                out.push(0xfe);
            }
        }
        // M5a Step 4: 書かれたときだけ足す。
        if let Some(v) = def.war_margin_jitter {
            put_str(&mut out, "war_margin_jitter");
            out.extend_from_slice(&v.raw().to_le_bytes());
        }
        if let Some(vp) = &def.victory_points {
            put_str(&mut out, "victory_points");
            for (key, value) in [("attack", vp.attack), ("defend", vp.defend)] {
                if let Some(v) = value {
                    put_str(&mut out, key);
                    out.extend_from_slice(&v.raw().to_le_bytes());
                }
            }
            out.push(0xfd);
        }
        out.push(0xff);
    }
    out
}
