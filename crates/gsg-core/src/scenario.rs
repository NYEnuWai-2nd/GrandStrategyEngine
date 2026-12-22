//! `scenario.json` (任意ファイル): 開始日時・ティック単位・暦・UI ラベル・既定の乱数シード。
//!
//! ファイルが無ければ [`Scenario::default`] (1936-01-01 00:00 / hour / 標準の月日数 /
//! `国家`・`地方`・`県`) を使う。不正な暦は [`LoadError::InvalidScenarioCalendar`] になり、
//! reload ではロールバックされる。
//!
//! ```json
//! {
//!   "start": { "year": 1936, "month": 1, "day": 1, "hour": 0 },
//!   "tick_unit": "hour",
//!   "calendar": { "month_days": [31,28,31,30,31,30,31,31,30,31,30,31], "month_names": null },
//!   "labels": { "realm": "国家", "state": "地方", "province": "県" },
//!   "seed": 0,
//!   "rules": { "unit_speed": 18 },
//!   "display": { "name": "日本 8 地方", "version": "1.0", "category": "light", "sea_color": [154, 178, 198] }
//! }
//! ```
//!
//! `rules` (任意) はシミュレーションのルール定数。`rules.unit_speed` はユニットが 1 tick に進む
//! 辺コスト量 ([`Fixed`])。省略時は [`DEFAULT_UNIT_SPEED`]。指定値は `data_hash` に含める
//! (省略時は何も書かないので、`rules` を持たない既存アセットの `data_hash` は変わらない)。
//!
//! M3c の戦闘ルール (`unit_max_strength` / `combat_damage_rate` / `defender_bonus` /
//! `combat_spread_permille` / `retreat_threshold` / `recovery_per_day`) も同じく任意で、
//! 指定されたものだけ `data_hash` に書く。
//!
//! M4a の資源・補充・編成 (`initial_stockpile` / `max_stockpile` / `base_daily_income` /
//! `province_daily_income` / `reinforce_cost_per_strength` / `recruit_cost` /
//! `recruit_initial_strength`) と勝敗 (`victory_land_ratio` / `max_days`) も任意。
//! 資源のルールが 1 つも指定されていない (かつ `realms.json` に `stockpile` も無い) と資源の仕組み
//! 全体が無効になり、M3c の挙動のまま。`victory_land_ratio` が無いと勝敗判定はしない。
//!
//! M4a Step 4 の NPC AI の調整値 (`ai_declare_war` / `ai_war_strength_ratio` / `ai_attack_ratio` /
//! `ai_reserve_stockpile`) も任意で、指定されたものだけ `data_hash` に書く。AI 担当の Realm が
//! 無ければ使われない。M4b-1 の `ai_profiles` (任意) は陣営ごとの調整値 ([`crate::ai_profile`])。
//!
//! M5a Step 4 の `capital_tag` (任意) は本来の首都を表す州タグの名前で、指定したときだけ臨時首都の
//! 仕組み ([`crate::capitals`]) が動き、`data_hash` に書く。
//!
//! M5b の `truce_days` (任意。既定 0 = 停戦なし) は講和後に同じ陣営どうしが宣戦できない日数で、
//! 指定したときだけ `data_hash` に書く ([`crate::cession`])。
//!
//! M5b Step 2 の `peace_proposal_days` (任意。既定 30) はプレイヤーへの講和の提案が答えを待つ日数で、
//! 指定したときだけ `data_hash` に書く ([`crate::peace`])。
//!
//! M6 の `diplomacy` (任意) は防衛同盟と包囲網の規則 ([`DiplomacyRules`]、[`crate::diplomacy`])。
//! 書いたときだけ外交の仕組みが動き、`data_hash` に書く。
//!
//! M7a の `display` (任意) は表示名・バージョン・区分・海の色 ([`ScenarioDisplay`])。表示専用で、ハッシュの対象外。
//!
//! `seed` (任意。既定 `0`) は **実行パラメータ** 扱いで `data_hash` に含めない
//! (リプレイログ側に記録する)。`World::reseed` / CLI の `--seed` で上書きできる。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ai_profile::AiProfileDef;
use crate::clock::{CalendarDate, CalendarDays, GameClock, TickUnit};
use crate::fixed::Fixed;
use crate::types::LoadError;

/// `rules.unit_speed` の既定値 (1 tick あたり辺コスト 18)。
///
/// 日本地図 (`assets/`) の陸-陸の隣接辺コストの中央値は 421 (92 本、四分位 332 / 535)。
/// 18 なら中央値の辺を `ceil(421 / 18) = 24` tick (= 1 日、`tick_unit = hour`) で渡れる。
pub const DEFAULT_UNIT_SPEED: Fixed = Fixed::from_int(18);

/// `rules.unit_max_strength` の既定値 (兵力の上限・初期値)。
pub const DEFAULT_UNIT_MAX_STRENGTH: Fixed = Fixed::from_int(100);
/// `rules.combat_damage_rate` の既定値 (1 tick に与える損害 = 自軍総兵力 × この値)。
pub const DEFAULT_COMBAT_DAMAGE_RATE: Fixed = Fixed::from_milli(10);
/// `rules.defender_bonus` の既定値 (防御側の与える損害の倍率)。
pub const DEFAULT_DEFENDER_BONUS: Fixed = Fixed::from_milli(1250);
/// `rules.combat_spread_permille` の既定値 (損害のばらつき ±20%)。
pub const DEFAULT_COMBAT_SPREAD_PERMILLE: u32 = 200;
/// `rules.retreat_threshold` の既定値 (兵力が上限のこの割合を下回ると退却)。
pub const DEFAULT_RETREAT_THRESHOLD: Fixed = Fixed::from_milli(300);
/// `rules.recovery_per_day` の既定値 (1 日に回復する兵力)。
pub const DEFAULT_RECOVERY_PER_DAY: Fixed = Fixed::from_int(5);
/// `rules.ai_war_strength_ratio` の既定値 (AI は総兵力が隣国の総兵力に対する必要兵力
/// ([`crate::required_attack_strength`]) のこの倍以上なら宣戦する)。
///
/// M4a Step 7 で「総兵力の比」から「必要兵力に掛ける余裕の倍率」に読み替えた。旧既定値 1.5 は
/// 既定の `defender_bonus` 1.25 (必要兵力 ≈ 守備兵力 × 1.118) で 1.5 ÷ 1.118 ≈ 1.34 に当たるので、
/// 丸めて 1.35 とする。
pub const DEFAULT_AI_WAR_STRENGTH_RATIO: Fixed = Fixed::from_milli(1350);
/// `rules.ai_attack_ratio` の既定値 (AI は防御側の兵力に対する必要兵力のこの倍を集めて攻撃する)。
///
/// M4a Step 7 で必要兵力に掛ける余裕の倍率に読み替えた。旧既定値 1.2 は既定の `defender_bonus` で
/// 1.2 ÷ 1.118 ≈ 1.07 に当たるので、丸めて 1.1 とする。
pub const DEFAULT_AI_ATTACK_RATIO: Fixed = Fixed::from_milli(1100);

/// シミュレーションのルール定数 (`scenario.json` の `rules`)。
///
/// 各値は「ファイルで指定されたか」を保持する (`None` = 省略 = 既定値)。`data_hash` は
/// 指定された値だけを書くので、`rules` を持たないアセットのハッシュは互換のまま。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    pub unit_speed: Option<Fixed>,
    /// 兵力の上限・初期値 (正)。
    pub unit_max_strength: Option<Fixed>,
    /// 1 tick に与える損害 = 自軍総兵力 × この値 (0 以上)。
    pub combat_damage_rate: Option<Fixed>,
    /// 防御側の与える損害の倍率 (0 以上)。
    pub defender_bonus: Option<Fixed>,
    /// 損害のばらつき (1/1000 単位の整数、0..=1000)。損害に `1 + r/1000` (`r` は `±spread` の一様乱数) を掛ける。
    pub combat_spread_permille: Option<u32>,
    /// 兵力が `unit_max_strength × この値` を下回ったユニットは退却する (0..=1)。
    pub retreat_threshold: Option<Fixed>,
    /// 戦闘していない自陣営支配下のユニットが 1 日に回復する兵力 (0 以上)。
    pub recovery_per_day: Option<Fixed>,
    /// M4a: 各 Realm の資源の初期値 (0 以上。`realms.json` の `stockpile` が優先)。
    pub initial_stockpile: Option<Fixed>,
    /// M4a: 資源の上限 (0 以上。省略時は上限なし)。
    pub max_stockpile: Option<Fixed>,
    /// M4a: 毎日の基本収入 (0 以上。陸プロヴィンスを 1 つ以上支配している Realm だけが得る)。
    pub base_daily_income: Option<Fixed>,
    /// M4a: 直接支配している陸プロヴィンス 1 つあたりの毎日の収入 (0 以上)。
    pub province_daily_income: Option<Fixed>,
    /// M4a: 兵力 1 の回復 (補充) にかかる資源 (0 以上。0 / 省略なら補充は無料)。
    pub reinforce_cost_per_strength: Option<Fixed>,
    /// M4a: `RecruitUnit` の費用 (0 以上)。
    pub recruit_cost: Option<Fixed>,
    /// M4a: 編成したユニットの兵力 (`0 < v <= unit_max_strength`。省略時は `unit_max_strength`)。
    pub recruit_initial_strength: Option<Fixed>,
    /// M4a Step 3 追補: 占領地 (支配しているが所有していない土地) でも `RecruitUnit` できるか
    /// (省略時は `false` = 自国が所有し、かつ支配している土地だけ)。
    pub recruit_in_occupied: Option<bool>,
    /// M4a: 勝利に必要な陸地の支配率 (0..=1)。省略時は勝敗判定をしない。
    pub victory_land_ratio: Option<Fixed>,
    /// M4a: 対局の日数上限 (1 以上。`victory_land_ratio` と一緒に指定する)。開始日から数えて
    /// この日数に達した日次処理で、支配率が最も高い陣営の勝ちになる。
    pub max_days: Option<u32>,
    /// M4a Step 4: AI が宣戦するか (省略時は `false` = AI は宣戦しない)。
    pub ai_declare_war: Option<bool>,
    /// M4a Step 4: AI が宣戦する兵力比の閾値 (自陣営の総兵力 >= 隣国の総兵力 × この値。正の値)。
    pub ai_war_strength_ratio: Option<Fixed>,
    /// M4a Step 4: AI が攻撃に集める兵力 = 防御側の兵力 × この値 (正の値)。
    pub ai_attack_ratio: Option<Fixed>,
    /// M4a Step 4: AI が編成のときに残す資源の予備 (0 以上。省略時は 0)。
    pub ai_reserve_stockpile: Option<Fixed>,
    /// M5a Step 4: 「本来の首都」を表す州タグ (`provinces.json` の `tags`。省略時は首都・臨時首都の
    /// 仕組みを使わない)。各陣営の本来の首都は、ロード時にその陣営が所有するこのタグの州のうち
    /// ID の最小のもの ([`crate::capitals`])。
    pub capital_tag: Option<String>,
    /// M5b: 講和した陣営どうしが宣戦できない日数 (0..=[`MAX_TRUCE_DAYS`]。省略時・0 は停戦なし)。
    /// 講和した日から数えてこの日数が過ぎた日の日次処理で停戦が明ける ([`crate::cession`])。
    pub truce_days: Option<u32>,
    /// M5b Step 2: プレイヤーへの講和の提案の期限 (1..=[`MAX_PEACE_PROPOSAL_DAYS`] 日。省略時は
    /// [`DEFAULT_PEACE_PROPOSAL_DAYS`])。提案した日 + この日数の日次処理で答えが無ければ拒否とみなす。
    pub peace_proposal_days: Option<u32>,
    /// M6: 防衛同盟と包囲網 ([`crate::diplomacy`])。省略時は外交の仕組みを使わない (外交コマンドはすべて
    /// [`CommandError::DiplomacyDisabled`](crate::CommandError::DiplomacyDisabled)、`data_hash` にも書かない)。
    pub diplomacy: Option<DiplomacyRules>,
}

/// M6: `rules.diplomacy` (省略した項目は既定値。[`crate::diplomacy`])。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DiplomacyRules {
    /// 1 陣営が結べる同盟の数の上限 (0..=16。既定 1)。
    pub max_allies: u8,
    /// 同盟を破棄した組の停戦の日数 (1..=[`MAX_TRUCE_DAYS`]。既定 90)。
    pub break_truce_days: u32,
    /// プレイヤーへの同盟の提案の期限 (1..=[`MAX_PEACE_PROPOSAL_DAYS`] 日。既定 30)。
    pub alliance_proposal_days: u32,
    /// 拒否・期限切れの後に同じ組で提案できない日数 (0..=[`MAX_TRUCE_DAYS`]。0 = 待たない。既定 180)。
    pub reject_cooldown_days: u32,
    /// 包囲網の標的になれる陸地の支配率 (`0 < v <= 1`。既定 0.30)。
    pub coalition_threshold: Fixed,
    /// 標的の支配率がこれを下回ると包囲網が解散する (`0 <= v < coalition_threshold`。既定 0.20)。
    pub coalition_dissolve_ratio: Fixed,
}

/// M6: `rules.diplomacy` の既定値。
pub const DEFAULT_MAX_ALLIES: u8 = 1;
pub const MAX_MAX_ALLIES: u8 = 16;
pub const DEFAULT_BREAK_TRUCE_DAYS: u32 = 90;
pub const DEFAULT_ALLIANCE_PROPOSAL_DAYS: u32 = 30;
pub const DEFAULT_REJECT_COOLDOWN_DAYS: u32 = 180;
pub const DEFAULT_COALITION_THRESHOLD: Fixed = Fixed::from_milli(300);
pub const DEFAULT_COALITION_DISSOLVE_RATIO: Fixed = Fixed::from_milli(200);

impl Default for DiplomacyRules {
    fn default() -> Self {
        Self {
            max_allies: DEFAULT_MAX_ALLIES,
            break_truce_days: DEFAULT_BREAK_TRUCE_DAYS,
            alliance_proposal_days: DEFAULT_ALLIANCE_PROPOSAL_DAYS,
            reject_cooldown_days: DEFAULT_REJECT_COOLDOWN_DAYS,
            coalition_threshold: DEFAULT_COALITION_THRESHOLD,
            coalition_dissolve_ratio: DEFAULT_COALITION_DISSOLVE_RATIO,
        }
    }
}

impl DiplomacyRules {
    /// 値域の検証 (ロード時)。
    fn validate(&self) -> Result<(), LoadError> {
        let bad = |key: &'static str, value: String, expected: &'static str| {
            Err(LoadError::InvalidRule { key, value, expected })
        };
        if self.max_allies > MAX_MAX_ALLIES {
            return bad("diplomacy.max_allies", self.max_allies.to_string(), "0..=16");
        }
        if self.break_truce_days == 0 || self.break_truce_days > MAX_TRUCE_DAYS {
            return bad("diplomacy.break_truce_days", self.break_truce_days.to_string(), "1..=36500");
        }
        if self.alliance_proposal_days == 0 || self.alliance_proposal_days > MAX_PEACE_PROPOSAL_DAYS {
            return bad(
                "diplomacy.alliance_proposal_days",
                self.alliance_proposal_days.to_string(),
                "1..=3650",
            );
        }
        if self.reject_cooldown_days > MAX_TRUCE_DAYS {
            return bad(
                "diplomacy.reject_cooldown_days",
                self.reject_cooldown_days.to_string(),
                "0..=36500",
            );
        }
        let t = self.coalition_threshold;
        if t <= Fixed::ZERO || t > Fixed::ONE {
            return bad("diplomacy.coalition_threshold", t.to_string(), "0 < v <= 1");
        }
        let d = self.coalition_dissolve_ratio;
        if d < Fixed::ZERO || d >= t {
            return bad(
                "diplomacy.coalition_dissolve_ratio",
                d.to_string(),
                "0 <= v < coalition_threshold",
            );
        }
        Ok(())
    }
}

/// M5b: `rules.truce_days` の上限。
pub const MAX_TRUCE_DAYS: u32 = 36_500;
/// M5b Step 2: `rules.peace_proposal_days` の既定値と上限。
pub const DEFAULT_PEACE_PROPOSAL_DAYS: u32 = 30;
pub const MAX_PEACE_PROPOSAL_DAYS: u32 = 3_650;

impl Rules {
    /// ユニットが 1 tick に進む辺コスト量 (省略時は [`DEFAULT_UNIT_SPEED`])。
    pub fn unit_speed(&self) -> Fixed {
        self.unit_speed.unwrap_or(DEFAULT_UNIT_SPEED)
    }

    pub fn unit_max_strength(&self) -> Fixed {
        self.unit_max_strength.unwrap_or(DEFAULT_UNIT_MAX_STRENGTH)
    }

    pub fn combat_damage_rate(&self) -> Fixed {
        self.combat_damage_rate.unwrap_or(DEFAULT_COMBAT_DAMAGE_RATE)
    }

    pub fn defender_bonus(&self) -> Fixed {
        self.defender_bonus.unwrap_or(DEFAULT_DEFENDER_BONUS)
    }

    pub fn combat_spread_permille(&self) -> u32 {
        self.combat_spread_permille
            .unwrap_or(DEFAULT_COMBAT_SPREAD_PERMILLE)
    }

    pub fn retreat_threshold(&self) -> Fixed {
        self.retreat_threshold.unwrap_or(DEFAULT_RETREAT_THRESHOLD)
    }

    pub fn recovery_per_day(&self) -> Fixed {
        self.recovery_per_day.unwrap_or(DEFAULT_RECOVERY_PER_DAY)
    }

    /// 資源の仕組み (収入・補充の費用・編成) が有効か: 資源のルールが 1 つでも指定されているか。
    /// (`realms.json` の `stockpile` だけでも有効になる。そちらは [`World::resources_enabled`](crate::World::resources_enabled) が見る。)
    pub fn resource_rules_specified(&self) -> bool {
        [
            self.initial_stockpile,
            self.max_stockpile,
            self.base_daily_income,
            self.province_daily_income,
            self.reinforce_cost_per_strength,
            self.recruit_cost,
            self.recruit_initial_strength,
        ]
        .iter()
        .any(Option::is_some)
    }

    pub fn initial_stockpile(&self) -> Fixed {
        self.initial_stockpile.unwrap_or(Fixed::ZERO)
    }

    pub fn base_daily_income(&self) -> Fixed {
        self.base_daily_income.unwrap_or(Fixed::ZERO)
    }

    pub fn province_daily_income(&self) -> Fixed {
        self.province_daily_income.unwrap_or(Fixed::ZERO)
    }

    pub fn reinforce_cost_per_strength(&self) -> Fixed {
        self.reinforce_cost_per_strength.unwrap_or(Fixed::ZERO)
    }

    pub fn recruit_cost(&self) -> Fixed {
        self.recruit_cost.unwrap_or(Fixed::ZERO)
    }

    /// 編成したユニットの兵力 (省略時は `unit_max_strength`)。
    pub fn recruit_initial_strength(&self) -> Fixed {
        self.recruit_initial_strength
            .unwrap_or_else(|| self.unit_max_strength())
    }

    /// 勝敗判定が有効か (`victory_land_ratio` が指定されているか)。
    pub fn victory_enabled(&self) -> bool {
        self.victory_land_ratio.is_some()
    }

    /// 占領地でも編成できるか (省略時は `false`)。
    pub fn recruit_in_occupied(&self) -> bool {
        self.recruit_in_occupied.unwrap_or(false)
    }

    /// AI が宣戦するか (省略時は `false`)。
    pub fn ai_declare_war(&self) -> bool {
        self.ai_declare_war.unwrap_or(false)
    }

    pub fn ai_war_strength_ratio(&self) -> Fixed {
        self.ai_war_strength_ratio
            .unwrap_or(DEFAULT_AI_WAR_STRENGTH_RATIO)
    }

    pub fn ai_attack_ratio(&self) -> Fixed {
        self.ai_attack_ratio.unwrap_or(DEFAULT_AI_ATTACK_RATIO)
    }

    pub fn ai_reserve_stockpile(&self) -> Fixed {
        self.ai_reserve_stockpile.unwrap_or(Fixed::ZERO)
    }

    /// 退却の閾値となる兵力 (`unit_max_strength × retreat_threshold`)。これを **下回る** と退却する。
    pub fn retreat_strength(&self) -> Fixed {
        self.unit_max_strength() * self.retreat_threshold()
    }

    /// 値域の検証 (ロード時)。
    fn validate(&self) -> Result<(), LoadError> {
        if let Some(speed) = self.unit_speed {
            if speed <= Fixed::ZERO {
                return Err(LoadError::InvalidUnitSpeed { value: speed });
            }
        }
        let bad = |key: &'static str, value: String, expected: &'static str| {
            Err(LoadError::InvalidRule {
                key,
                value,
                expected,
            })
        };
        if let Some(v) = self.unit_max_strength {
            if v <= Fixed::ZERO {
                return bad("unit_max_strength", v.to_string(), "正の値 / must be positive");
            }
        }
        for (key, value) in [
            ("combat_damage_rate", self.combat_damage_rate),
            ("defender_bonus", self.defender_bonus),
            ("recovery_per_day", self.recovery_per_day),
        ] {
            if let Some(v) = value {
                if v < Fixed::ZERO {
                    return bad(key, v.to_string(), "0 以上 / must be >= 0");
                }
            }
        }
        if let Some(v) = self.combat_spread_permille {
            if v > 1000 {
                return bad("combat_spread_permille", v.to_string(), "0..=1000");
            }
        }
        if let Some(v) = self.retreat_threshold {
            if v < Fixed::ZERO || v > Fixed::ONE {
                return bad("retreat_threshold", v.to_string(), "0..=1");
            }
        }
        for (key, value) in [
            ("initial_stockpile", self.initial_stockpile),
            ("max_stockpile", self.max_stockpile),
            ("base_daily_income", self.base_daily_income),
            ("province_daily_income", self.province_daily_income),
            ("reinforce_cost_per_strength", self.reinforce_cost_per_strength),
            ("recruit_cost", self.recruit_cost),
        ] {
            if let Some(v) = value {
                if v < Fixed::ZERO {
                    return bad(key, v.to_string(), "0 以上 / must be >= 0");
                }
            }
        }
        if let (Some(init), Some(max)) = (self.initial_stockpile, self.max_stockpile) {
            if init > max {
                return bad(
                    "initial_stockpile",
                    init.to_string(),
                    "max_stockpile 以下 / must be <= max_stockpile",
                );
            }
        }
        if let Some(v) = self.recruit_initial_strength {
            if v <= Fixed::ZERO || v > self.unit_max_strength() {
                return bad(
                    "recruit_initial_strength",
                    v.to_string(),
                    "0 より大きく unit_max_strength 以下 / must be in (0, unit_max_strength]",
                );
            }
        }
        if let Some(v) = self.victory_land_ratio {
            if v < Fixed::ZERO || v > Fixed::ONE {
                return bad("victory_land_ratio", v.to_string(), "0..=1");
            }
        }
        if let Some(v) = self.max_days {
            if v == 0 {
                return bad("max_days", v.to_string(), "1 以上 / must be >= 1");
            }
            if self.victory_land_ratio.is_none() {
                return bad(
                    "max_days",
                    v.to_string(),
                    "victory_land_ratio と一緒に指定してください / requires victory_land_ratio",
                );
            }
        }
        for (key, value) in [
            ("ai_war_strength_ratio", self.ai_war_strength_ratio),
            ("ai_attack_ratio", self.ai_attack_ratio),
        ] {
            if let Some(v) = value {
                if v <= Fixed::ZERO {
                    return bad(key, v.to_string(), "正の値 / must be positive");
                }
            }
        }
        if let Some(v) = self.ai_reserve_stockpile {
            if v < Fixed::ZERO {
                return bad("ai_reserve_stockpile", v.to_string(), "0 以上 / must be >= 0");
            }
        }
        if let Some(v) = self.truce_days {
            if v > MAX_TRUCE_DAYS {
                return bad("truce_days", v.to_string(), "0..=36500");
            }
        }
        if let Some(v) = self.peace_proposal_days {
            if v == 0 || v > MAX_PEACE_PROPOSAL_DAYS {
                return bad("peace_proposal_days", v.to_string(), "1..=3650");
            }
        }
        if let Some(d) = &self.diplomacy {
            d.validate()?;
        }
        if let Some(tag) = &self.capital_tag {
            if !crate::catalog::is_valid_id(tag) {
                return bad(
                    "capital_tag",
                    tag.clone(),
                    "英小文字で始まる州タグ / must be a province tag id",
                );
            }
        }
        Ok(())
    }
}

pub const DEFAULT_REALM_LABEL: &str = "国家";
pub const DEFAULT_STATE_LABEL: &str = "地方";
pub const DEFAULT_PROVINCE_LABEL: &str = "県";
/// `labels.resource` の既定値 (M4a の資源の呼び名)。
pub const DEFAULT_RESOURCE_LABEL: &str = "物資";

/// HUD・マップモードボタン・選択パネルの見出しに使う UI ラベル。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Labels {
    pub realm: String,
    pub state: String,
    pub province: String,
    /// 資源の呼び名 (M4a。既定 [`DEFAULT_RESOURCE_LABEL`])。既定値のときは `data_hash` に書かない。
    pub resource: String,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            realm: DEFAULT_REALM_LABEL.to_string(),
            state: DEFAULT_STATE_LABEL.to_string(),
            province: DEFAULT_PROVINCE_LABEL.to_string(),
            resource: DEFAULT_RESOURCE_LABEL.to_string(),
        }
    }
}

/// 遊び方の区分 (`scenario.json` の `display.category`)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenarioCategory {
    /// 手軽 (短時間で遊べ、ルールを 1 行で説明できる)。
    Light,
    /// 本格。
    Full,
}

/// `display.name` の長さの上限 (文字数)。
pub const MAX_SCENARIO_NAME_CHARS: usize = 40;

/// シナリオの表示名・バージョン・区分・海の色 (`scenario.json` の任意の `display`。書くなら `name` だけが必須)。
///
/// 表示専用で、`data_hash` と `state_hash` の対象にしない (名前や番号を変えただけで、既存のセーブと
/// リプレイが読めなくなるのを防ぐ)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioDisplay {
    /// 日本語の表示名 (前後の空白を除いて 1〜[`MAX_SCENARIO_NAME_CHARS`] 文字)。
    /// ほかの言語の名前は `loc/<言語>.json` の `scenario.name`。
    pub name: String,
    /// シナリオのバージョン (`<整数>.<整数>` か `<整数>.<整数>.<整数>`。エンジンの版とは別)。無ければ表示しない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// 遊び方の区分。無ければ表示しない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<ScenarioCategory>,
    /// 地図の海と地図の外の色 (sRGB の `[r, g, b]`)。無ければ画面側の既定の色。
    /// `provinces.json` の `sea_rgb` は地図画像の識別色で、これとは別。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sea_color: Option<[u8; 3]>,
}

impl ScenarioDisplay {
    /// 値の規則を検証し、名前の前後の空白を除く。
    fn validated(mut self) -> Result<Self, LoadError> {
        let invalid = |key, value: &str, expected| LoadError::InvalidScenarioDisplay {
            key,
            value: value.to_string(),
            expected,
        };
        let name = self.name.trim();
        if name.is_empty()
            || name.chars().count() > MAX_SCENARIO_NAME_CHARS
            || name.chars().any(char::is_control)
        {
            return Err(invalid(
                "name",
                &self.name,
                "前後の空白を除いて 1〜40 文字、制御文字なし / 1 to 40 characters without control characters",
            ));
        }
        let is_number = |s: &str| {
            !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'))
        };
        if let Some(version) = &self.version {
            if !matches!(version.split('.').count(), 2 | 3) || !version.split('.').all(is_number) {
                return Err(invalid(
                    "version",
                    version,
                    "`1.0` か `1.0.0` のように、整数 2〜3 個をドットで区切る / 2 or 3 dot-separated integers without `v` or leading zeros",
                ));
            }
        }
        self.name = name.to_string();
        Ok(self)
    }
}

/// 検証済みのシナリオ定義。`World` に保持され、[`World::format_datetime`](crate::World) と
/// HUD が参照する。`calendar` は [`CalendarDays`] (検証済み) なので再検証は不要。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scenario {
    pub start: CalendarDate,
    pub tick_unit: TickUnit,
    pub calendar: CalendarDays,
    /// 月名 (`month_days` と同じ長さ)。`None` なら日付表示は数字。
    pub month_names: Option<Vec<String>>,
    pub labels: Labels,
    /// 既定の乱数シード (ロード時に `World` の PRNG をこれで初期化する)。`data_hash` の対象外。
    pub seed: u64,
    /// ルール定数 (`rules`)。指定された値は `data_hash` の対象。
    pub rules: Rules,
    /// M4b-1: AI プロファイル (名前順。[`crate::ai_profile`])。定義があれば `data_hash` の対象。
    pub ai_profiles: BTreeMap<String, AiProfileDef>,
    /// M7a: 表示名・バージョン・区分。`data_hash` と `state_hash` の対象外。
    pub display: Option<ScenarioDisplay>,
}

impl Scenario {
    /// `tick == 0` が `start` の時計。暦・開始日時・ティック単位はこのシナリオのもの。
    pub fn new_clock(&self) -> GameClock {
        GameClock::with_start(self.start, self.tick_unit, self.calendar)
    }

    /// 月表示用テキスト。月名があればそれ、無ければ 2 桁の数字 (`"01"`)。
    pub fn month_text(&self, month: u8) -> String {
        let Some(index) = month.checked_sub(1) else {
            return format!("{month:02}");
        };
        match self
            .month_names
            .as_ref()
            .and_then(|names| names.get(usize::from(index)))
        {
            Some(name) => name.clone(),
            None => format!("{month:02}"),
        }
    }
}

/// `scenario.json` の生表現 (未検証)。ローダーが [`ScenarioFile::into_scenario`] で検証する。
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScenarioFile {
    start: CalendarDate,
    tick_unit: TickUnit,
    calendar: CalendarFile,
    labels: Labels,
    seed: u64,
    rules: Rules,
    ai_profiles: BTreeMap<String, AiProfileDef>,
    display: Option<ScenarioDisplay>,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct CalendarFile {
    month_days: Vec<u16>,
    month_names: Option<Vec<String>>,
}

impl Default for CalendarFile {
    fn default() -> Self {
        Self {
            month_days: crate::clock::DEFAULT_MONTH_DAYS.to_vec(),
            month_names: None,
        }
    }
}

fn invalid_calendar(reason: impl Into<String>) -> LoadError {
    LoadError::InvalidScenarioCalendar {
        reason: reason.into(),
    }
}

impl ScenarioFile {
    /// 生表現を検証して [`Scenario`] にする。
    ///
    /// - `calendar.month_days` は 1 か月以上・各月 1..=255 日・合計が 1 年
    /// - `start.month` は暦の範囲内、`start.day` はその月の範囲内、`start.hour` は 0..=23
    /// - `calendar.month_names` を指定するなら月数と同じ長さ
    /// - `display` は [`ScenarioDisplay`] の規則どおり
    pub fn into_scenario(self) -> Result<Scenario, LoadError> {
        let calendar = CalendarDays::from_slice(&self.calendar.month_days)
            .map_err(|e| invalid_calendar(e.to_string()))?;

        // 開始日時の範囲検証。月名の有無に関係なく CalendarDate は u8 なのでここで弾く。
        let month_len = calendar
            .month_len(self.start.month)
            .ok_or_else(|| {
                invalid_calendar(format!(
                    "開始月 start.month {} が暦の月数 {} の範囲外です / start month out of range",
                    self.start.month,
                    calendar.month_count()
                ))
            })?;
        if self.start.day == 0 || u16::from(self.start.day) > month_len {
            return Err(invalid_calendar(format!(
                "開始日 start.day {} が {} 月 (1..={}) の範囲外です / start day out of range",
                self.start.day, self.start.month, month_len
            )));
        }
        if self.start.hour > 23 {
            return Err(invalid_calendar(format!(
                "開始時刻 start.hour {} が 0..=23 の範囲外です / start hour out of range",
                self.start.hour
            )));
        }
        if let Some(names) = &self.calendar.month_names {
            if names.len() != calendar.month_count() {
                return Err(invalid_calendar(format!(
                    "月名 month_names の数 {} が月数 {} と一致しません / month names length mismatch",
                    names.len(),
                    calendar.month_count()
                )));
            }
        }

        self.rules.validate()?;
        crate::ai_profile::validate_profiles(&self.ai_profiles)?;

        Ok(Scenario {
            start: self.start,
            tick_unit: self.tick_unit,
            calendar,
            month_names: self.calendar.month_names,
            labels: self.labels,
            seed: self.seed,
            rules: self.rules,
            ai_profiles: self.ai_profiles,
            display: self.display.map(ScenarioDisplay::validated).transpose()?,
        })
    }

    /// `display` だけを検証して取り出す (ほかの項目の値は検証しない)。
    pub(crate) fn into_display(self) -> Result<Option<ScenarioDisplay>, LoadError> {
        self.display.map(ScenarioDisplay::validated).transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Result<Scenario, LoadError> {
        serde_json::from_str::<ScenarioFile>(json)
            .map_err(|e| invalid_calendar(format!("JSON error: {e}")))
            .and_then(ScenarioFile::into_scenario)
    }

    #[test]
    fn defaults_match_m2() {
        let s = Scenario::default();
        assert_eq!(s.start, CalendarDate::default());
        assert_eq!(s.tick_unit, TickUnit::Hour);
        assert_eq!(s.calendar.month_days(), &crate::clock::DEFAULT_MONTH_DAYS);
        assert_eq!(s.calendar.days_in_year(), 365);
        assert_eq!(s.month_names, None);
        assert_eq!(s.labels, Labels::default());
        assert_eq!(
            (s.labels.realm.as_str(), s.labels.state.as_str(), s.labels.province.as_str()),
            ("国家", "地方", "県")
        );
        assert_eq!(s.new_clock().format_datetime(), "1936-01-01 00:00");
    }

    #[test]
    fn empty_object_is_all_defaults() {
        let s = parse("{}").unwrap();
        assert_eq!(s, Scenario::default());
    }

    #[test]
    fn parses_custom_calendar_start_and_labels() {
        let s = parse(
            r#"{
                "start": { "year": 1940, "month": 5, "day": 15, "hour": 12 },
                "tick_unit": "day",
                "calendar": {
                    "month_days": [30,30,30,30,30,30,30,30,30,30,30,30],
                    "month_names": ["M1","M2","M3","M4","M5","M6","M7","M8","M9","M10","M11","M12"]
                },
                "labels": { "realm": "国", "state": "州", "province": "郡" }
            }"#,
        )
        .unwrap();
        assert_eq!(
            s.start,
            CalendarDate {
                year: 1940,
                month: 5,
                day: 15,
                hour: 12
            }
        );
        assert_eq!(s.tick_unit, TickUnit::Day);
        assert_eq!(s.calendar.days_in_year(), 360);
        assert_eq!(s.month_text(5), "M5");
        assert_eq!(s.labels.province, "郡");
        // Day 単位は開始時刻を日付に反映しない (M2 互換で 00 時)。
        let mut clock = s.new_clock();
        assert_eq!(clock.start_date(), s.start);
        assert_eq!(clock.current_date().hour, 0);
        clock.tick_unit = crate::clock::TickUnit::Hour;
        assert_eq!(clock.current_date(), s.start);
    }

    #[test]
    fn seed_is_optional_and_parsed_as_u64() {
        assert_eq!(parse("{}").unwrap().seed, 0);
        assert_eq!(parse(r#"{ "seed": 42 }"#).unwrap().seed, 42);
        assert_eq!(
            parse(r#"{ "seed": 18446744073709551615 }"#).unwrap().seed,
            u64::MAX
        );
        assert!(serde_json::from_str::<ScenarioFile>(r#"{ "seed": -1 }"#).is_err());
    }

    #[test]
    fn rules_unit_speed_is_optional_and_validated() {
        let s = parse("{}").unwrap();
        assert_eq!(s.rules.unit_speed, None);
        assert_eq!(s.rules.unit_speed(), DEFAULT_UNIT_SPEED);
        assert_eq!(DEFAULT_UNIT_SPEED, Fixed::from_int(18));
        let s = parse(r#"{ "rules": { "unit_speed": 2.5 } }"#).unwrap();
        assert_eq!(s.rules.unit_speed(), Fixed::from_milli(2500));
        let s = parse(r#"{ "rules": { "unit_speed": "0.001" } }"#).unwrap();
        assert_eq!(s.rules.unit_speed(), Fixed::from_milli(1));
        let s = parse(r#"{ "rules": {} }"#).unwrap();
        assert_eq!(s.rules.unit_speed, None);
        for bad in [r#"{ "rules": { "unit_speed": 0 } }"#, r#"{ "rules": { "unit_speed": -1 } }"#] {
            assert!(
                matches!(
                    serde_json::from_str::<ScenarioFile>(bad).unwrap().into_scenario(),
                    Err(LoadError::InvalidUnitSpeed { .. })
                ),
                "{bad}"
            );
        }
        assert!(serde_json::from_str::<ScenarioFile>(r#"{ "rules": { "unit_speed": 0.0001 } }"#).is_err());
        assert!(serde_json::from_str::<ScenarioFile>(r#"{ "rules": { "speed": 1 } }"#).is_err());
    }

    #[test]
    fn combat_rules_have_defaults_and_are_validated() {
        let s = parse("{}").unwrap();
        let r = &s.rules;
        assert_eq!(r.unit_max_strength(), Fixed::from_int(100));
        assert_eq!(r.combat_damage_rate(), Fixed::from_milli(10));
        assert_eq!(r.defender_bonus(), Fixed::from_milli(1250));
        assert_eq!(r.combat_spread_permille(), 200);
        assert_eq!(r.retreat_threshold(), Fixed::from_milli(300));
        assert_eq!(r.recovery_per_day(), Fixed::from_int(5));
        assert_eq!(r.retreat_strength(), Fixed::from_int(30));
        let s = parse(
            r#"{ "rules": { "unit_max_strength": 50, "combat_damage_rate": "0.02", "defender_bonus": 1,
                 "combat_spread_permille": 0, "retreat_threshold": 0.5, "recovery_per_day": 0 } }"#,
        )
        .unwrap();
        assert_eq!(s.rules.retreat_strength(), Fixed::from_int(25));
        assert_eq!(s.rules.combat_spread_permille(), 0);
        for bad in [
            r#"{ "rules": { "unit_max_strength": 0 } }"#,
            r#"{ "rules": { "combat_damage_rate": -0.1 } }"#,
            r#"{ "rules": { "defender_bonus": -1 } }"#,
            r#"{ "rules": { "combat_spread_permille": 1001 } }"#,
            r#"{ "rules": { "retreat_threshold": 1.1 } }"#,
            r#"{ "rules": { "recovery_per_day": -5 } }"#,
        ] {
            assert!(
                matches!(
                    serde_json::from_str::<ScenarioFile>(bad).unwrap().into_scenario(),
                    Err(LoadError::InvalidRule { .. })
                ),
                "{bad}"
            );
        }
        assert!(serde_json::from_str::<ScenarioFile>(r#"{ "rules": { "combat_spread_permille": 1.5 } }"#).is_err());
    }

    #[test]
    fn resource_and_victory_rules_are_optional_and_validated() {
        let s = parse("{}").unwrap();
        assert!(!s.rules.resource_rules_specified());
        assert!(!s.rules.victory_enabled());
        assert_eq!(s.labels.resource, "物資");
        let s = parse(
            r#"{ "labels": { "resource": "金" },
                 "rules": { "initial_stockpile": 10, "max_stockpile": 100, "base_daily_income": 1,
                 "province_daily_income": "0.5", "reinforce_cost_per_strength": 2, "recruit_cost": 30,
                 "recruit_initial_strength": 40, "victory_land_ratio": 0.75, "max_days": 365 } }"#,
        )
        .unwrap();
        assert!(s.rules.resource_rules_specified());
        assert!(s.rules.victory_enabled());
        assert_eq!(s.labels.resource, "金");
        assert_eq!(s.rules.province_daily_income(), Fixed::from_milli(500));
        assert_eq!(s.rules.recruit_initial_strength(), Fixed::from_int(40));
        assert_eq!(s.rules.max_days, Some(365));
        // 1 つでも指定すれば資源の仕組みが有効。編成時の兵力の既定は unit_max_strength。
        let s = parse(r#"{ "rules": { "recruit_cost": 0 } }"#).unwrap();
        assert!(s.rules.resource_rules_specified());
        assert_eq!(s.rules.recruit_initial_strength(), DEFAULT_UNIT_MAX_STRENGTH);
        for bad in [
            r#"{ "rules": { "initial_stockpile": -1 } }"#,
            r#"{ "rules": { "max_stockpile": -1 } }"#,
            r#"{ "rules": { "base_daily_income": -1 } }"#,
            r#"{ "rules": { "province_daily_income": -1 } }"#,
            r#"{ "rules": { "reinforce_cost_per_strength": -1 } }"#,
            r#"{ "rules": { "recruit_cost": -1 } }"#,
            r#"{ "rules": { "initial_stockpile": 11, "max_stockpile": 10 } }"#,
            r#"{ "rules": { "recruit_initial_strength": 0 } }"#,
            r#"{ "rules": { "recruit_initial_strength": 101 } }"#,
            r#"{ "rules": { "unit_max_strength": 50, "recruit_initial_strength": 60 } }"#,
            r#"{ "rules": { "victory_land_ratio": 1.001 } }"#,
            r#"{ "rules": { "victory_land_ratio": -0.1 } }"#,
            r#"{ "rules": { "victory_land_ratio": 0.5, "max_days": 0 } }"#,
            r#"{ "rules": { "max_days": 10 } }"#,
        ] {
            assert!(
                matches!(
                    serde_json::from_str::<ScenarioFile>(bad).unwrap().into_scenario(),
                    Err(LoadError::InvalidRule { .. })
                ),
                "{bad}"
            );
        }
        assert!(serde_json::from_str::<ScenarioFile>(r#"{ "rules": { "max_days": -1 } }"#).is_err());
    }

    #[test]
    fn partial_labels_fall_back_per_field() {
        let s = parse(r#"{ "labels": { "province": "県" } }"#).unwrap();
        assert_eq!(s.labels.realm, "国家");
        assert_eq!(s.labels.state, "地方");
        assert_eq!(s.labels.province, "県");
    }

    #[test]
    fn display_is_optional_and_validated() {
        assert_eq!(parse("{}").unwrap().display, None);
        let with = |name: &str, version: &str| {
            let d = serde_json::json!({ "display": { "name": name, "version": version, "category": "full" } });
            serde_json::from_value::<ScenarioFile>(d).unwrap().into_scenario()
        };
        let d = with(" 日本・本格 ", "1.12").unwrap().display.unwrap();
        assert_eq!(
            (d.name.as_str(), d.version.as_deref(), d.category),
            ("日本・本格", Some("1.12"), Some(ScenarioCategory::Full))
        );
        for ok in ["0.0", "1.0.0", "0.10.2", "2026.12.22"] {
            assert_eq!(with("a", ok).unwrap().display.unwrap().version.as_deref(), Some(ok));
        }
        // 必須なのは名前だけ。バージョンと区分は、片方だけでも書ける。
        let only = |json: &str| parse(json).unwrap().display.unwrap();
        let d = only(r#"{ "display": { "name": "a" } }"#);
        assert_eq!((d.version, d.category), (None, None));
        let d = only(r#"{ "display": { "name": "a", "version": "1.0" } }"#);
        assert_eq!((d.version.as_deref(), d.category), (Some("1.0"), None));
        let d = only(r#"{ "display": { "name": "a", "category": "light" } }"#);
        assert_eq!((d.version, d.category, d.sea_color), (None, Some(ScenarioCategory::Light), None));
        let d = only(r#"{ "display": { "name": "a", "sea_color": [154, 178, 198] } }"#);
        assert_eq!(d.sea_color, Some([154, 178, 198]));
        assert!(with(&"あ".repeat(40), "0.9").is_ok());
        for (name, version, key) in [
            ("", "1.0", "name"),
            ("  \u{3000}", "1.0", "name"),
            (&"あ".repeat(41), "1.0", "name"),
            ("a\nb", "1.0", "name"),
            ("a", "v1.0", "version"),
            ("a", "1", "version"),
            ("a", "01.0", "version"),
            ("a", "1.00", "version"),
            ("a", "1.0.0.0", "version"),
            ("a", "1.0.", "version"),
            ("a", "1..0", "version"),
            ("a", "1.0.01", "version"),
            ("a", "1.0-rc1", "version"),
            ("a", "1.0\n", "version"),
            ("a", "１.０", "version"),
            ("a", "1.", "version"),
            ("a", ".5", "version"),
            ("a", " 1.0", "version"),
            ("a", "+1.0", "version"),
            ("a", "", "version"),
        ] {
            match with(name, version) {
                Err(LoadError::InvalidScenarioDisplay { key: k, .. }) => assert_eq!(k, key, "{name:?} {version:?}"),
                other => panic!("{name:?} {version:?}: {other:?}"),
            }
        }
        // 名前の欠落・未知の区分・未知のキーは JSON の段階で拒否する。
        for bad in [
            r#"{ "display": {} }"#,
            r#"{ "display": { "version": "1.0", "category": "light" } }"#,
            r#"{ "display": { "name": "a", "version": 1.0, "category": "light" } }"#,
            r#"{ "display": { "name": "a", "version": "1.0", "category": "casual" } }"#,
            r#"{ "display": { "name": "a", "sea_color": [1, 2] } }"#,
            r#"{ "display": { "name": "a", "sea_color": [1, 2, 256] } }"#,
            r##"{ "display": { "name": "a", "sea_color": "#9AB2C6" } }"##,
            r#"{ "display": { "name": "a", "version": "1.0", "category": "light", "author": "b" } }"#,
        ] {
            assert!(serde_json::from_str::<ScenarioFile>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_invalid_calendars() {
        for json in [
            r#"{ "calendar": { "month_days": [] } }"#,
            r#"{ "calendar": { "month_days": [31,0,31] } }"#,
            r#"{ "calendar": { "month_days": [1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17] } }"#,
            r#"{ "calendar": { "month_days": [300] } }"#,
            r#"{ "calendar": { "month_days": [30,30], "month_names": ["a"] } }"#,
            r#"{ "start": { "year": 1936, "month": 13, "day": 1, "hour": 0 } }"#,
            r#"{ "start": { "year": 1936, "month": 0, "day": 1, "hour": 0 } }"#,
            r#"{ "start": { "year": 1936, "month": 2, "day": 29, "hour": 0 } }"#,
            r#"{ "start": { "year": 1936, "month": 1, "day": 1, "hour": 24 } }"#,
        ] {
            assert!(
                matches!(parse(json), Err(LoadError::InvalidScenarioCalendar { .. })),
                "{json}"
            );
        }
    }
}
