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
//!
//! # 講和の重み (M5b Step 2)
//! `peace` に講和の受諾判定 ([`crate::peace`]) の重みと、AI から講和を提案するか (`propose`) を書く。
//!
//! ```json
//! "default": { "peace": { "propose": true, "strength": "1", "occupation": "2", "victory_points": "1",
//!                         "capital": "1", "per_year": "0.5", "stalled_per_year": "0", "cession": "2", "threshold": "0",
//!                         "min_days": 90, "weariness": "realm.war_weariness / 100" } }
//! ```
//!
//! どの陣営のプロファイルにも `peace` が無いシナリオでは、AI は講和を提案せず、戦争の開始日も記録しない
//! (判断も `state_hash` も M5b Step 1 と同じ)。受諾判定そのもの (プレイヤーの提案への答え) は既定の重みで動く。
//! `weariness` は陣営 (`realm`) を束縛した fixed の式で、ロード時に型を検査する。
//!
//! # 同盟の重み (M6)
//! `alliance` に同盟の受諾判定 ([`crate::diplomacy::alliance_acceptance`]) の重みを書く。書かなければ
//! [`AiAlliance::default`] で判定し、`data_hash` にも書かない。
//!
//! ```json
//! "default": { "alliance": { "shared_enemy": 40, "common_threat": 25, "threat_ratio": "0.25",
//!                            "strong_power": 30, "strong_ratio": "0.35", "neighbor": -10,
//!                            "per_ally": 15, "threshold": 10 } }
//! ```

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

/// M5b Step 2: `peace` の生表現 (モジュール説明の「講和の重み」。省略した項目は既定値)。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiPeaceDef {
    /// 月初に AI から講和を提案するか (既定 `false`)。
    pub propose: Option<bool>,
    /// 兵力差 `(自 − 相手) / (自 + 相手)` の重み。
    pub strength: Option<Fixed>,
    /// 占領の差 (相手の領土のうち占領した割合 − 自領土のうち占領された割合) の重み。
    pub occupation: Option<Fixed>,
    /// 県の価値 = `1 + 勝利点 × victory_points`。
    pub victory_points: Option<Fixed>,
    /// 本来の首都の喪失 (相手の首都の占領) の重み。
    pub capital: Option<Fixed>,
    /// 戦争 1 年 (365 日) あたりに下がる継戦意欲。
    pub per_year: Option<Fixed>,
    /// 戦線が動かない (両陣営の間で支配が変わらない) 1 年あたりに下がる継戦意欲。
    pub stalled_per_year: Option<Fixed>,
    /// 割譲の差 (失う県の割合 − 得る県の割合) の重み。
    pub cession: Option<Fixed>,
    /// 継戦意欲がこの値未満なら受諾する。
    pub threshold: Option<Fixed>,
    /// AI が提案するのは戦争がこの日数以上続いてから (既定 90)。
    pub min_days: Option<u32>,
    /// 厭戦の式 (陣営を束縛した fixed。値の分だけ継戦意欲を下げる)。
    pub weariness: Option<String>,
}

/// 講和の重みの既定値。
pub const DEFAULT_PEACE_MIN_DAYS: u32 = 90;
/// 講和の重み (`strength` など) の上限。
pub const MAX_AI_PEACE_WEIGHT: i64 = 100;

/// M5b Step 2: 解決済みの講和の重み。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiPeace {
    pub propose: bool,
    pub strength: Fixed,
    pub occupation: Fixed,
    pub victory_points: Fixed,
    pub capital: Fixed,
    pub per_year: Fixed,
    pub stalled_per_year: Fixed,
    pub cession: Fixed,
    pub threshold: Fixed,
    pub min_days: u32,
    /// 厭戦の式を書いたプロファイルの名前 (式は [`crate::World`] がロード時に型付けして持つ)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weariness: Option<String>,
}

impl Default for AiPeace {
    fn default() -> Self {
        Self {
            propose: false,
            strength: Fixed::ONE,
            occupation: Fixed::from_int(2),
            victory_points: Fixed::ONE,
            capital: Fixed::ONE,
            per_year: Fixed::from_milli(500),
            stalled_per_year: Fixed::ZERO,
            cession: Fixed::from_int(2),
            threshold: Fixed::ZERO,
            min_days: DEFAULT_PEACE_MIN_DAYS,
            weariness: None,
        }
    }
}

impl AiPeaceDef {
    fn fixed_entries(&self) -> [(&'static str, Option<Fixed>); 8] {
        [
            ("strength", self.strength),
            ("occupation", self.occupation),
            ("victory_points", self.victory_points),
            ("capital", self.capital),
            ("per_year", self.per_year),
            ("stalled_per_year", self.stalled_per_year),
            ("cession", self.cession),
            ("threshold", self.threshold),
        ]
    }
}

/// M6: `alliance` の生表現 (モジュール説明の「同盟の重み」。省略した項目は既定値)。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiAllianceDef {
    /// AI から同盟を提案するか (既定 `false`。Step 1 では受諾判定だけに使い、提案はしない)。
    pub propose: Option<bool>,
    /// 共通の戦争相手がいるときに足す (0..=100)。
    pub shared_enemy: Option<Fixed>,
    /// どちらかに隣接する強国 (支配率 `threat_ratio` 以上) がいるときに足す (0..=100)。
    pub common_threat: Option<Fixed>,
    /// 共通の脅威とみなす支配率 (`0 < v <= 1`)。
    pub threat_ratio: Option<Fixed>,
    /// 自分か相手が強国 (支配率 `strong_ratio` 以上) なら引く (0..=100)。
    pub strong_power: Option<Fixed>,
    /// 強国とみなす支配率 (`0 < v <= 1`)。
    pub strong_ratio: Option<Fixed>,
    /// 相手と隣接しているときに足す (負 = 国境の対立。-100..=100)。
    pub neighbor: Option<Fixed>,
    /// 自分の既存の同盟 1 つごとに引く (0..=100)。
    pub per_ally: Option<Fixed>,
    /// 合計がこの値以上なら受諾する (-100..=100)。
    pub threshold: Option<Fixed>,
}

impl AiAllianceDef {
    fn fixed_entries(&self) -> [(&'static str, Option<Fixed>); 8] {
        [
            ("shared_enemy", self.shared_enemy),
            ("common_threat", self.common_threat),
            ("threat_ratio", self.threat_ratio),
            ("strong_power", self.strong_power),
            ("strong_ratio", self.strong_ratio),
            ("neighbor", self.neighbor),
            ("per_ally", self.per_ally),
            ("threshold", self.threshold),
        ]
    }
}

/// M6: 解決済みの同盟の重み ([`crate::diplomacy::alliance_acceptance`])。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AiAlliance {
    pub propose: bool,
    pub shared_enemy: Fixed,
    pub common_threat: Fixed,
    pub threat_ratio: Fixed,
    pub strong_power: Fixed,
    pub strong_ratio: Fixed,
    pub neighbor: Fixed,
    pub per_ally: Fixed,
    pub threshold: Fixed,
}

impl Default for AiAlliance {
    fn default() -> Self {
        Self {
            propose: false,
            shared_enemy: Fixed::from_int(40),
            common_threat: Fixed::from_int(25),
            threat_ratio: Fixed::from_milli(250),
            strong_power: Fixed::from_int(30),
            strong_ratio: Fixed::from_milli(350),
            neighbor: Fixed::from_int(-10),
            per_ally: Fixed::from_int(15),
            threshold: Fixed::from_int(10),
        }
    }
}

/// 同盟の重みの上限 (`shared_enemy` など)。
pub const MAX_AI_ALLIANCE_WEIGHT: i64 = 100;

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
    /// M5b Step 2: 講和の重み (書かなければ出力にも出ない)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peace: Option<AiPeaceDef>,
    /// M6: 同盟の重み (書かなければ出力にも出ない)。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alliance: Option<AiAllianceDef>,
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
    /// M5b Step 2: 講和の重み (`peace` を書かなければ既定値)。
    #[serde(skip)]
    pub peace: AiPeace,
    /// M6: 同盟の重み (`alliance` を書かなければ既定値)。
    #[serde(skip)]
    pub alliance: AiAlliance,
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
            peace: AiPeace::default(),
            alliance: AiAlliance::default(),
        }
    }

    /// `rules` の上に `profiles` の `default` (あれば) と `name` のプロファイル (検証済み) を重ねる。
    pub fn resolve(rules: &Rules, profiles: &BTreeMap<String, AiProfileDef>, name: Option<&str>) -> Self {
        let mut p = Self::from_rules(rules);
        if let Some(def) = profiles.get(DEFAULT_PROFILE_NAME) {
            p.overlay(DEFAULT_PROFILE_NAME, def);
        }
        if let Some(name) = name {
            if let Some(def) = profiles.get(name) {
                p.overlay(name, def);
            }
            p.name = Some(name.to_string());
        }
        p
    }

    /// `def` の指定された項目だけを上書きする。
    fn overlay(&mut self, name: &str, def: &AiProfileDef) {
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
        if let Some(d) = &def.peace {
            let w = &mut p.peace;
            if let Some(v) = d.propose {
                w.propose = v;
            }
            let slots: [(&mut Fixed, Option<Fixed>); 8] = [
                (&mut w.strength, d.strength),
                (&mut w.occupation, d.occupation),
                (&mut w.victory_points, d.victory_points),
                (&mut w.capital, d.capital),
                (&mut w.per_year, d.per_year),
                (&mut w.stalled_per_year, d.stalled_per_year),
                (&mut w.cession, d.cession),
                (&mut w.threshold, d.threshold),
            ];
            for (slot, value) in slots {
                if let Some(v) = value {
                    *slot = v;
                }
            }
            if let Some(v) = d.min_days {
                w.min_days = v;
            }
            if d.weariness.is_some() {
                w.weariness = Some(name.to_string());
            }
        }
        if let Some(d) = &def.alliance {
            let w = &mut p.alliance;
            if let Some(v) = d.propose {
                w.propose = v;
            }
            let slots: [(&mut Fixed, Option<Fixed>); 8] = [
                (&mut w.shared_enemy, d.shared_enemy),
                (&mut w.common_threat, d.common_threat),
                (&mut w.threat_ratio, d.threat_ratio),
                (&mut w.strong_power, d.strong_power),
                (&mut w.strong_ratio, d.strong_ratio),
                (&mut w.neighbor, d.neighbor),
                (&mut w.per_ally, d.per_ally),
                (&mut w.threshold, d.threshold),
            ];
            for (slot, value) in slots {
                if let Some(v) = value {
                    *slot = v;
                }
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
        if let Some(peace) = &def.peace {
            let max = Fixed::from_int(MAX_AI_PEACE_WEIGHT);
            for (key, value) in peace.fixed_entries() {
                let Some(v) = value else { continue };
                // threshold だけは負も書ける (継戦意欲がこの値未満なら受諾)。
                let min = if key == "threshold" { -max } else { Fixed::ZERO };
                if v < min || v > max {
                    return Err(invalid(
                        name,
                        format!("peace.{key} {v} は {min}..={max} / out of range"),
                    ));
                }
            }
            if let Some(v) = peace.min_days {
                if v > 36500 {
                    return Err(invalid(name, format!("peace.min_days {v} は 0..=36500 / out of range")));
                }
            }
            if peace.weariness.as_deref().is_some_and(|w| w.trim().is_empty()) {
                return Err(invalid(name, "peace.weariness が空です / empty expression"));
            }
        }
        if let Some(alliance) = &def.alliance {
            let max = Fixed::from_int(MAX_AI_ALLIANCE_WEIGHT);
            for (key, value) in alliance.fixed_entries() {
                let Some(v) = value else { continue };
                let ok = match key {
                    // 比率は 0 < v <= 1。
                    "threat_ratio" | "strong_ratio" => v > Fixed::ZERO && v <= Fixed::ONE,
                    // 隣接と閾値は負も書ける。
                    "neighbor" | "threshold" => v >= -max && v <= max,
                    _ => v >= Fixed::ZERO && v <= max,
                };
                if !ok {
                    let range = match key {
                        "threat_ratio" | "strong_ratio" => "0 < v <= 1",
                        "neighbor" | "threshold" => "-100..=100",
                        _ => "0..=100",
                    };
                    return Err(invalid(
                        name,
                        format!("alliance.{key} {v} は {range} / out of range"),
                    ));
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
        // M5b Step 2: 書かれたときだけ足す。
        if let Some(peace) = &def.peace {
            put_str(&mut out, "peace");
            if let Some(v) = peace.propose {
                put_str(&mut out, "propose");
                out.push(u8::from(v));
            }
            for (key, value) in peace.fixed_entries() {
                if let Some(v) = value {
                    put_str(&mut out, key);
                    out.extend_from_slice(&v.raw().to_le_bytes());
                }
            }
            if let Some(v) = peace.min_days {
                put_str(&mut out, "min_days");
                out.extend_from_slice(&v.to_le_bytes());
            }
            if let Some(w) = &peace.weariness {
                put_str(&mut out, "weariness");
                put_str(&mut out, w);
            }
            out.push(0xfc);
        }
        // M6: 書かれたときだけ足す。
        if let Some(alliance) = &def.alliance {
            put_str(&mut out, "alliance");
            if let Some(v) = alliance.propose {
                put_str(&mut out, "propose");
                out.push(u8::from(v));
            }
            for (key, value) in alliance.fixed_entries() {
                if let Some(v) = value {
                    put_str(&mut out, key);
                    out.extend_from_slice(&v.raw().to_le_bytes());
                }
            }
            out.push(0xfb);
        }
        out.push(0xff);
    }
    out
}
