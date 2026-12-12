//! 決定論的なゲーム内時計。
//!
//! `tick` を唯一の正 (Single Source of Truth) とし、カレンダー日時は純粋な変換で求める。
//! カレンダーは **うるう年なしの固定暦** で、既定は 365 日 (2 月は常に 28 日)。
//! 月ごとの日数は `scenario.json` から [`CalendarDays`] として設定できる。
//! `std::time` には一切依存しない。
//!
//! 再生速度・一時停止・実時間との対応は **持たない** (アプリ側の `TickDriver` の責務)。
//! 時計は `tick` と暦定義だけを持つ純粋な状態で、進行は `World::step` / `World::step_n` で行う。

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DEFAULT_START_YEAR: i32 = 1936;
pub const DEFAULT_START_MONTH: u8 = 1;
pub const DEFAULT_START_DAY: u8 = 1;
pub const DEFAULT_START_HOUR: u8 = 0;
/// 暦定義が保持できる月数の上限。`CalendarDays` を `Copy` に保つための固定長配列の長さ。
pub const MAX_MONTHS: usize = 16;
/// `World::step_n` が 1 回で受け付ける最大ティック数 (`TickUnit::Hour` で約 114 年分)。
pub const MAX_ADVANCE_TICKS: u32 = 1_000_000;

const HOURS_PER_DAY: u64 = 24;
/// 各月の日数 (うるう年なし)。`scenario.json` が無いときの既定暦。
pub const DEFAULT_MONTH_DAYS: [u16; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/// 暦定義の検証エラー。`scenario.json` の不正は `LoadError::InvalidScenarioCalendar` に変換する。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Error)]
pub enum CalendarError {
    #[error("月数が 0 です / calendar has no months")]
    NoMonths,
    #[error("月数 {count} が上限 {max} を超えています / too many months")]
    TooManyMonths { count: usize, max: usize },
    #[error("{month} 月の日数が 0 です / month {month} has 0 days")]
    ZeroMonthDays { month: usize },
    #[error("{month} 月の日数 {days} が 255 を超えています / month {month} is too long")]
    MonthTooLong { month: usize, days: u16 },
    #[error("開始月 {month} が暦の範囲 (1..={max}) 外です / start month out of range")]
    StartMonth { month: u8, max: usize },
    #[error("開始日 {day} が {month} 月の範囲外です / start day out of range")]
    StartDay { month: u8, day: u8 },
    #[error("開始時刻 {hour} が 0..=23 の範囲外です / start hour out of range")]
    StartHour { hour: u8 },
}

/// 固定暦 (うるう年なし)。各月の日数のみを持ち、`Copy` で `GameClock` に埋め込める。
///
/// `month_days` は 1..=[`MAX_MONTHS`] か月ぶんを使い、合計が 1 年になる。
/// 末尾の未使用スロットは常に 0 で、`month_days()` からは見えない。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CalendarDays {
    month_days: [u16; MAX_MONTHS],
    month_count: u8,
}

impl Default for CalendarDays {
    fn default() -> Self {
        Self::from_slice(&DEFAULT_MONTH_DAYS).expect("既定暦は常に有効")
    }
}

impl CalendarDays {
    /// 月ごとの日数から暦を作る。空・0 日・255 日超・月数超過はエラー。
    pub fn from_slice(days: &[u16]) -> Result<Self, CalendarError> {
        if days.is_empty() {
            return Err(CalendarError::NoMonths);
        }
        if days.len() > MAX_MONTHS {
            return Err(CalendarError::TooManyMonths {
                count: days.len(),
                max: MAX_MONTHS,
            });
        }
        for (i, &days_in_month) in days.iter().enumerate() {
            if days_in_month == 0 {
                return Err(CalendarError::ZeroMonthDays { month: i + 1 });
            }
            if days_in_month > u16::from(u8::MAX) {
                return Err(CalendarError::MonthTooLong {
                    month: i + 1,
                    days: days_in_month,
                });
            }
        }
        let mut month_days = [0u16; MAX_MONTHS];
        month_days[..days.len()].copy_from_slice(days);
        Ok(Self {
            month_days,
            month_count: days.len() as u8,
        })
    }

    pub fn month_count(&self) -> usize {
        usize::from(self.month_count)
    }

    /// 有効な月の日数 (`month_count()` 個)。
    pub fn month_days(&self) -> &[u16] {
        &self.month_days[..self.month_count()]
    }

    /// 1 年の日数 (全月の合計)。
    pub fn days_in_year(&self) -> u64 {
        self.month_days().iter().map(|&d| u64::from(d)).sum()
    }

    /// `month` (1 始まり) の日数。範囲外は `None`。
    pub fn month_len(&self, month: u8) -> Option<u16> {
        let index = usize::from(month.checked_sub(1)?);
        self.month_days().get(index).copied()
    }

    /// `start` の日付から `elapsed_days` 日後の `(year, month, day)`。
    ///
    /// `start` は検証済みの日付を渡す前提。範囲外でもパニックせず、月・日は
    /// 暦の範囲へクランプして解釈する。
    pub fn date_after_days(
        &self,
        start_year: i32,
        start_month: u8,
        start_day: u8,
        elapsed_days: u64,
    ) -> (i32, u8, u8) {
        let count = self.month_count();
        let month_index = usize::from(start_month.saturating_sub(1)).min(count - 1);
        let day_in_month = u64::from(start_day.max(1) - 1);
        let start_of_month: u64 = self.month_days()[..month_index]
            .iter()
            .map(|&d| u64::from(d))
            .sum();
        let absolute = start_of_month
            .saturating_add(day_in_month)
            .saturating_add(elapsed_days);
        let days_per_year = self.days_in_year();
        let years = absolute / days_per_year;
        let mut rest = absolute % days_per_year;
        let year = i64::from(start_year)
            .saturating_add(i64::try_from(years).unwrap_or(i64::MAX))
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        for (i, &len) in self.month_days().iter().enumerate() {
            let len = u64::from(len);
            if rest < len {
                return (year, i as u8 + 1, rest as u8 + 1);
            }
            rest -= len;
        }
        unreachable!("day-of-year is always < days_in_year")
    }
}

/// 1 ティックが表す時間単位。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TickUnit {
    #[default]
    Hour,
    Day,
}

/// 表示・イベント通知用のカレンダー日時 (`tick` からの純粋変換結果)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CalendarDate {
    pub year: i32,
    /// `1..=` 暦の月数
    pub month: u8,
    /// `1..=` その月の日数
    pub day: u8,
    /// `0..=23` (`TickUnit::Day` のときは常に 0)
    pub hour: u8,
}

impl Default for CalendarDate {
    fn default() -> Self {
        Self {
            year: DEFAULT_START_YEAR,
            month: DEFAULT_START_MONTH,
            day: DEFAULT_START_DAY,
            hour: DEFAULT_START_HOUR,
        }
    }
}

/// ゲーム内時計。
///
/// `tick == 0` が `start_*` の日時。暦は [`CalendarDays`] を値で持ち、
/// `World` の `scenario` からロード時に設定される。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameClock {
    pub tick: u64,
    pub tick_unit: TickUnit,
    pub start_year: i32,
    /// 開始月 (1 始まり)。
    pub start_month: u8,
    /// 開始日 (1 始まり)。
    pub start_day: u8,
    /// 開始時刻 (`TickUnit::Hour` のときだけ日付計算に使う)。
    pub start_hour: u8,
    pub calendar: CalendarDays,
}

impl Default for GameClock {
    fn default() -> Self {
        Self::new(DEFAULT_START_YEAR, TickUnit::Hour)
    }
}

impl GameClock {
    /// `start_year-01-01 00:00` の時計 (既定暦)。
    pub fn new(start_year: i32, tick_unit: TickUnit) -> Self {
        Self {
            tick: 0,
            tick_unit,
            start_year,
            start_month: DEFAULT_START_MONTH,
            start_day: DEFAULT_START_DAY,
            start_hour: DEFAULT_START_HOUR,
            calendar: CalendarDays::default(),
        }
    }

    /// 任意の開始日時・暦から作る (`tick == 0` が `start` の瞬間)。
    pub fn with_start(start: CalendarDate, tick_unit: TickUnit, calendar: CalendarDays) -> Self {
        Self {
            tick: 0,
            tick_unit,
            start_year: start.year,
            start_month: start.month,
            start_day: start.day,
            start_hour: start.hour,
            calendar,
        }
    }

    /// 開始日時。
    pub fn start_date(&self) -> CalendarDate {
        CalendarDate {
            year: self.start_year,
            month: self.start_month,
            day: self.start_day,
            hour: self.start_hour,
        }
    }

    /// 開始時点からの経過日数 (端数時間は切り捨て)。
    pub fn total_days(&self) -> u64 {
        match self.tick_unit {
            TickUnit::Hour => self.tick / HOURS_PER_DAY,
            TickUnit::Day => self.tick,
        }
    }

    /// 表示日付・日跨ぎイベントに使う通算日インデックス (`0` = 開始日)。
    ///
    /// 開始時刻が 00 時以外なら、[`GameClock::total_days`] より 1 日進むことがある。
    /// `DayChanged` の発火判定もこの値を使う。
    pub fn day_index(&self) -> u64 {
        match self.tick_unit {
            TickUnit::Hour => {
                u64::from(self.start_hour).saturating_add(self.tick) / HOURS_PER_DAY
            }
            TickUnit::Day => self.tick,
        }
    }

    /// 次に [`GameClock::day_index`] が増える (日付が変わる) までの tick 数 (常に 1 以上)。
    ///
    /// `World::step_n` の一括進行を日付境界で区切るのに使う。
    pub fn ticks_to_next_day(&self) -> u64 {
        match self.tick_unit {
            TickUnit::Hour => {
                let hour = u64::from(self.start_hour).saturating_add(self.tick) % HOURS_PER_DAY;
                HOURS_PER_DAY - hour
            }
            TickUnit::Day => 1,
        }
    }

    /// 開始日から `elapsed_days` 日後の `(year, month, day)`。
    pub fn ymd_at_day(&self, elapsed_days: u64) -> (i32, u8, u8) {
        self.calendar.date_after_days(
            self.start_year,
            self.start_month,
            self.start_day,
            elapsed_days,
        )
    }

    /// 現在ティックに対応するカレンダー日時。
    pub fn current_date(&self) -> CalendarDate {
        let hour = match self.tick_unit {
            TickUnit::Hour => {
                (u64::from(self.start_hour).saturating_add(self.tick) % HOURS_PER_DAY) as u8
            }
            TickUnit::Day => 0,
        };
        let (year, month, day) = self.ymd_at_day(self.day_index());
        CalendarDate {
            year,
            month,
            day,
            hour,
        }
    }

    /// HUD・ログ表示用 (月名なし)。`Hour` → `"1936-01-01 00:00"`、`Day` → `"1936-01-01"`。
    ///
    /// 暦に月名がある場合は [`crate::World::format_datetime`] を使うこと。
    pub fn format_datetime(&self) -> String {
        let d = self.current_date();
        match self.tick_unit {
            TickUnit::Hour => format!("{:04}-{:02}-{:02} {:02}:00", d.year, d.month, d.day, d.hour),
            TickUnit::Day => format!("{:04}-{:02}-{:02}", d.year, d.month, d.day),
        }
    }

    /// 既定暦 (`start_year-01-01` 起点) で経過日数を `(year, month, day)` に変換する。
    /// M2 互換の便利関数。独自暦は [`CalendarDays::date_after_days`] を使う。
    pub fn days_to_ymd(start_year: i32, total_days: u64) -> (i32, u8, u8) {
        CalendarDays::default().date_after_days(start_year, 1, 1, total_days)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_world;
    use crate::types::{CommandError, WorldEvent};

    #[test]
    fn default_starts_at_1936_01_01_00_00() {
        let c = GameClock::default();
        assert_eq!(c.tick, 0);
        assert_eq!(c.tick_unit, TickUnit::Hour);
        assert_eq!(c.format_datetime(), "1936-01-01 00:00");
        assert_eq!(
            c.current_date(),
            CalendarDate {
                year: 1936,
                month: 1,
                day: 1,
                hour: 0
            }
        );
    }

    #[test]
    fn days_to_ymd_fixed_365_calendar() {
        assert_eq!(GameClock::days_to_ymd(1936, 0), (1936, 1, 1));
        assert_eq!(GameClock::days_to_ymd(1936, 30), (1936, 1, 31));
        assert_eq!(GameClock::days_to_ymd(1936, 31), (1936, 2, 1));
        assert_eq!(GameClock::days_to_ymd(1936, 58), (1936, 2, 28)); // 2 月は常に 28 日
        assert_eq!(GameClock::days_to_ymd(1936, 59), (1936, 3, 1));
        assert_eq!(GameClock::days_to_ymd(1936, 364), (1936, 12, 31));
        assert_eq!(GameClock::days_to_ymd(1936, 365), (1937, 1, 1));
        assert_eq!(GameClock::days_to_ymd(1936, 365 * 4), (1940, 1, 1));
        assert_eq!(GameClock::days_to_ymd(-1, 365), (0, 1, 1));
    }

    #[test]
    fn hour_and_day_units_convert() {
        let c = GameClock {
            tick: 25,
            ..GameClock::default()
        };
        assert_eq!(c.total_days(), 1);
        assert_eq!(c.format_datetime(), "1936-01-02 01:00");
        let mut d = GameClock::new(1936, TickUnit::Day);
        d.tick = 31;
        assert_eq!(d.total_days(), 31);
        assert_eq!(d.format_datetime(), "1936-02-01");
        assert_eq!(d.current_date().hour, 0);
    }

    #[test]
    fn thirteen_month_calendar_is_accepted() {
        let cal = CalendarDays::from_slice(&[28; 13]).unwrap();
        assert_eq!(cal.month_count(), 13);
        assert_eq!(cal.days_in_year(), 364);
        assert_eq!(cal.month_len(13), Some(28));
        assert_eq!(cal.month_len(14), None);
        assert!(CalendarDays::from_slice(&[1; MAX_MONTHS + 1]).is_err());
    }

    #[test]
    fn custom_30_day_calendar_drives_dates_and_year_boundary() {
        let cal = CalendarDays::from_slice(&[30; 12]).unwrap();
        assert_eq!(cal.month_count(), 12);
        assert_eq!(cal.days_in_year(), 360);
        assert_eq!(cal.month_len(1), Some(30));
        assert_eq!(cal.month_len(13), None);

        let start = CalendarDate {
            year: 1936,
            month: 1,
            day: 1,
            hour: 0,
        };
        let mut c = GameClock::with_start(start, TickUnit::Hour, cal);
        assert_eq!(c.current_date(), start);
        c.tick = 29 * 24;
        assert_eq!(c.format_datetime(), "1936-01-30 00:00");
        c.tick = 30 * 24;
        assert_eq!(c.format_datetime(), "1936-02-01 00:00");
        c.tick = 360 * 24;
        assert_eq!(c.format_datetime(), "1937-01-01 00:00");
        // 既定暦 (365 日) の固定関数とは独立している。
        assert_eq!(GameClock::days_to_ymd(1936, 360), (1936, 12, 27));
    }

    #[test]
    fn start_date_and_hour_are_respected_by_hour_unit() {
        let start = CalendarDate {
            year: 2000,
            month: 12,
            day: 31,
            hour: 23,
        };
        let mut c = GameClock::with_start(start, TickUnit::Hour, CalendarDays::default());
        assert_eq!(c.current_date(), start);
        c.tick = 1;
        assert_eq!(
            c.current_date(),
            CalendarDate {
                year: 2001,
                month: 1,
                day: 1,
                hour: 0
            }
        );

        // Day 単位は M2 互換で開始時刻を日付に反映しない (常に 00 時)。
        let d = GameClock::with_start(start, TickUnit::Day, CalendarDays::default());
        assert_eq!(d.current_date().hour, 0);
        assert_eq!((d.start_month, d.start_day), (12, 31));
    }

    #[test]
    fn game_clock_remains_copy() {
        fn assert_copy<T: Copy>(_: &T) {}
        let c = GameClock::default();
        assert_copy(&c);
        let copied = c;
        assert_eq!(copied, c);
    }

    fn advance(w: &mut crate::World, n: u32) -> Vec<WorldEvent> {
        w.step_n(n).unwrap()
    }

    #[test]
    fn advance_hours_emits_day_and_month_events_at_exact_boundaries() {
        let mut w = sample_world();
        w.lookup_dirty = false;
        w.id_texture_dirty = false;

        assert_eq!(advance(&mut w, 0), vec![]);
        assert_eq!(w.clock.tick, 0);

        // 23h: 日跨ぎなし。
        assert_eq!(
            advance(&mut w, 23),
            vec![WorldEvent::TickAdvanced { tick: 23 }]
        );
        // 24h: 日跨ぎ。
        assert_eq!(
            advance(&mut w, 1),
            vec![
                WorldEvent::DayChanged {
                    year: 1936,
                    month: 1,
                    day: 2
                },
                WorldEvent::TickAdvanced { tick: 24 },
            ]
        );
        // 744h (31 日) まで進めると 2/1 に到達し MonthChanged。
        let ev = advance(&mut w, 744 - 24);
        // 1/3..=2/1 の 30 日分の DayChanged + MonthChanged + TickAdvanced。
        assert_eq!(ev.len(), 30 + 1 + 1);
        let months: Vec<_> = ev
            .iter()
            .filter(|e| matches!(e, WorldEvent::MonthChanged { .. }))
            .collect();
        assert_eq!(
            months,
            vec![&WorldEvent::MonthChanged {
                year: 1936,
                month: 2
            }]
        );
        // MonthChanged は 2/1 の DayChanged の直後。
        let pos = ev
            .iter()
            .position(|e| matches!(e, WorldEvent::MonthChanged { .. }))
            .unwrap();
        assert_eq!(
            ev[pos - 1],
            WorldEvent::DayChanged {
                year: 1936,
                month: 2,
                day: 1
            }
        );
        assert_eq!(w.clock.format_datetime(), "1936-02-01 00:00");

        // 8760h で翌年 1937-01-01。
        let mut w2 = sample_world();
        let ev = advance(&mut w2, 8760);
        assert_eq!(w2.clock.format_datetime(), "1937-01-01 00:00");
        assert_eq!(
            ev.iter()
                .filter(|e| matches!(e, WorldEvent::DayChanged { .. }))
                .count(),
            365
        );
        assert_eq!(
            ev.iter()
                .filter(|e| matches!(e, WorldEvent::MonthChanged { .. }))
                .count(),
            12
        );
        assert!(ev.contains(&WorldEvent::MonthChanged {
            year: 1937,
            month: 1
        }));
        assert_eq!(ev.last(), Some(&WorldEvent::TickAdvanced { tick: 8760 }));

        // 時間進行は GPU 再転送フラグを立てない。
        assert!(!w.lookup_dirty && !w.id_texture_dirty);
    }

    #[test]
    fn step_is_one_tick_and_matches_step_n_one() {
        let mut a = sample_world();
        let mut b = sample_world();
        for _ in 0..30 {
            assert_eq!(a.step(), b.step_n(1).unwrap());
        }
        assert_eq!(a.clock, b.clock);
        assert_eq!(a.clock.tick, 30);
        // 23 → 24 ティック目で日跨ぎ。
        let mut w = sample_world();
        for _ in 0..23 {
            assert_eq!(w.step().len(), 1, "日跨ぎ前は TickAdvanced のみ");
        }
        assert_eq!(
            w.step(),
            vec![
                WorldEvent::DayChanged {
                    year: 1936,
                    month: 1,
                    day: 2
                },
                WorldEvent::TickAdvanced { tick: 24 },
            ]
        );
    }

    #[test]
    fn split_advance_matches_single_advance() {
        let mut a = sample_world();
        let mut b = sample_world();
        let mut ev_a = advance(&mut a, 1000);
        ev_a.retain(|e| !matches!(e, WorldEvent::TickAdvanced { .. }));
        let mut ev_b = Vec::new();
        for _ in 0..1000 {
            ev_b.extend(advance(&mut b, 1));
        }
        ev_b.retain(|e| !matches!(e, WorldEvent::TickAdvanced { .. }));
        assert_eq!(ev_a, ev_b);
        assert_eq!(a.clock, b.clock);
    }

    #[test]
    fn tick_unit_day_emits_day_every_tick_and_month_on_first() {
        let mut w = sample_world();
        w.clock = GameClock::new(1936, TickUnit::Day);
        let ev = advance(&mut w, 1);
        assert_eq!(
            ev,
            vec![
                WorldEvent::DayChanged {
                    year: 1936,
                    month: 1,
                    day: 2
                },
                WorldEvent::TickAdvanced { tick: 1 }
            ]
        );
        // 1/2 → 2/1 (30 日進める): 30 DayChanged + MonthChanged + Tick。
        let ev = advance(&mut w, 30);
        assert_eq!(ev.len(), 30 + 1 + 1);
        assert!(ev.contains(&WorldEvent::MonthChanged {
            year: 1936,
            month: 2
        }));
        assert_eq!(w.clock.format_datetime(), "1936-02-01");
    }

    #[test]
    fn step_n_rejects_too_large_and_leaves_world_untouched() {
        let mut w = sample_world();
        let err = w.step_n(MAX_ADVANCE_TICKS + 1).unwrap_err();
        assert!(matches!(
            err,
            CommandError::TickCountTooLarge {
                requested,
                max: MAX_ADVANCE_TICKS
            } if requested == MAX_ADVANCE_TICKS + 1
        ));
        assert_eq!(w.clock.tick, 0);
        // 上限ちょうどは許可。
        assert!(w.step_n(MAX_ADVANCE_TICKS).is_ok());
        assert_eq!(w.clock.tick, u64::from(MAX_ADVANCE_TICKS));
    }

    #[test]
    fn time_advance_does_not_touch_gpu_dirty_flags() {
        let mut w = sample_world();
        w.lookup_dirty = false;
        w.id_texture_dirty = false;
        w.step_n(3).unwrap();
        w.step();
        assert_eq!(w.clock.tick, 4);
        assert!(!w.lookup_dirty && !w.id_texture_dirty);
    }
}
