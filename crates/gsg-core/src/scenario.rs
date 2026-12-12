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
//!   "rules": { "unit_speed": 18 }
//! }
//! ```
//!
//! `rules` (任意) はシミュレーションのルール定数。`rules.unit_speed` はユニットが 1 tick に進む
//! 辺コスト量 ([`Fixed`])。省略時は [`DEFAULT_UNIT_SPEED`]。指定値は `data_hash` に含める
//! (省略時は何も書かないので、`rules` を持たない既存アセットの `data_hash` は変わらない)。
//!
//! `seed` (任意。既定 `0`) は **実行パラメータ** 扱いで `data_hash` に含めない
//! (リプレイログ側に記録する)。`World::reseed` / CLI の `--seed` で上書きできる。

use serde::{Deserialize, Serialize};

use crate::clock::{CalendarDate, CalendarDays, GameClock, TickUnit};
use crate::fixed::Fixed;
use crate::types::LoadError;

/// `rules.unit_speed` の既定値 (1 tick あたり辺コスト 18)。
///
/// 日本地図 (`assets/`) の陸-陸の隣接辺コストの中央値は 421 (92 本、四分位 332 / 535)。
/// 18 なら中央値の辺を `ceil(421 / 18) = 24` tick (= 1 日、`tick_unit = hour`) で渡れる。
pub const DEFAULT_UNIT_SPEED: Fixed = Fixed::from_int(18);

/// シミュレーションのルール定数 (`scenario.json` の `rules`)。
///
/// 各値は「ファイルで指定されたか」を保持する (`None` = 省略 = 既定値)。`data_hash` は
/// 指定された値だけを書くので、`rules` を持たないアセットのハッシュは互換のまま。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    pub unit_speed: Option<Fixed>,
}

impl Rules {
    /// ユニットが 1 tick に進む辺コスト量 (省略時は [`DEFAULT_UNIT_SPEED`])。
    pub fn unit_speed(&self) -> Fixed {
        self.unit_speed.unwrap_or(DEFAULT_UNIT_SPEED)
    }
}

pub const DEFAULT_REALM_LABEL: &str = "国家";
pub const DEFAULT_STATE_LABEL: &str = "地方";
pub const DEFAULT_PROVINCE_LABEL: &str = "県";

/// HUD・マップモードボタン・選択パネルの見出しに使う UI ラベル。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Labels {
    pub realm: String,
    pub state: String,
    pub province: String,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            realm: DEFAULT_REALM_LABEL.to_string(),
            state: DEFAULT_STATE_LABEL.to_string(),
            province: DEFAULT_PROVINCE_LABEL.to_string(),
        }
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
#[serde(default)]
pub struct ScenarioFile {
    start: CalendarDate,
    tick_unit: TickUnit,
    calendar: CalendarFile,
    labels: Labels,
    seed: u64,
    rules: Rules,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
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

        if let Some(speed) = self.rules.unit_speed {
            if speed <= Fixed::ZERO {
                return Err(LoadError::InvalidUnitSpeed { value: speed });
            }
        }

        Ok(Scenario {
            start: self.start,
            tick_unit: self.tick_unit,
            calendar,
            month_names: self.calendar.month_names,
            labels: self.labels,
            seed: self.seed,
            rules: self.rules,
        })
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
    fn partial_labels_fall_back_per_field() {
        let s = parse(r#"{ "labels": { "province": "県" } }"#).unwrap();
        assert_eq!(s.labels.realm, "国家");
        assert_eq!(s.labels.state, "地方");
        assert_eq!(s.labels.province, "県");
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
