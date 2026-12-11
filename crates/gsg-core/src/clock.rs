//! 決定論的なゲーム内時計。
//!
//! `tick` を唯一の正 (Single Source of Truth) とし、カレンダー日時は純粋な変換で求める。
//! カレンダーは **うるう年なしの固定 365 日暦** (2 月は常に 28 日)。
//! `std::time` には一切依存しない。

use serde::{Deserialize, Serialize};

pub const MIN_SPEED: u8 = 1;
pub const MAX_SPEED: u8 = 5;
pub const DEFAULT_SPEED: u8 = 3;
pub const DEFAULT_START_YEAR: i32 = 1936;
/// `Command::AdvanceTicks` が 1 回で受け付ける最大ティック数 (`TickUnit::Hour` で約 114 年分)。
pub const MAX_ADVANCE_TICKS: u32 = 1_000_000;

const HOURS_PER_DAY: u64 = 24;
const DAYS_PER_YEAR: u64 = 365;
/// 各月の日数 (うるう年なし)。
const MONTH_DAYS: [u8; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/// 1 ティックが表す時間単位。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TickUnit {
    #[default]
    Hour,
    Day,
}

/// 表示・イベント通知用のカレンダー日時 (`tick` からの純粋変換結果)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CalendarDate {
    pub year: i32,
    /// `1..=12`
    pub month: u8,
    /// `1..=31`
    pub day: u8,
    /// `0..=23` (`TickUnit::Day` のときは常に 0)
    pub hour: u8,
}

/// ゲーム内時計。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameClock {
    pub tick: u64,
    /// `1..=5`
    pub speed: u8,
    pub paused: bool,
    pub tick_unit: TickUnit,
    pub start_year: i32,
}

impl Default for GameClock {
    fn default() -> Self {
        Self::new(DEFAULT_START_YEAR, TickUnit::Hour)
    }
}

impl GameClock {
    /// `start_year-01-01 00:00`、一時停止中、速度 3 の時計。
    pub fn new(start_year: i32, tick_unit: TickUnit) -> Self {
        Self {
            tick: 0,
            speed: DEFAULT_SPEED,
            paused: true,
            tick_unit,
            start_year,
        }
    }

    /// 開始時点 (`start_year-01-01 00:00`) からの経過日数。
    pub fn total_days(&self) -> u64 {
        match self.tick_unit {
            TickUnit::Hour => self.tick / HOURS_PER_DAY,
            TickUnit::Day => self.tick,
        }
    }

    /// 現在ティックに対応するカレンダー日時。
    pub fn current_date(&self) -> CalendarDate {
        let (year, month, day) = Self::days_to_ymd(self.start_year, self.total_days());
        let hour = match self.tick_unit {
            TickUnit::Hour => (self.tick % HOURS_PER_DAY) as u8,
            TickUnit::Day => 0,
        };
        CalendarDate {
            year,
            month,
            day,
            hour,
        }
    }

    /// HUD・ログ表示用。`Hour` → `"1936-01-01 00:00"`、`Day` → `"1936-01-01"`。
    pub fn format_datetime(&self) -> String {
        let d = self.current_date();
        match self.tick_unit {
            TickUnit::Hour => format!("{:04}-{:02}-{:02} {:02}:00", d.year, d.month, d.day, d.hour),
            TickUnit::Day => format!("{:04}-{:02}-{:02}", d.year, d.month, d.day),
        }
    }

    /// 経過日数 (`0` = `start_year-01-01`) を `(year, month, day)` に変換する (固定 365 日暦)。
    pub fn days_to_ymd(start_year: i32, total_days: u64) -> (i32, u8, u8) {
        let years = total_days / DAYS_PER_YEAR;
        let mut rest = (total_days % DAYS_PER_YEAR) as u16;
        let year = (i64::from(start_year) + years as i64)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        for (i, &len) in MONTH_DAYS.iter().enumerate() {
            if rest < u16::from(len) {
                return (year, i as u8 + 1, rest as u8 + 1);
            }
            rest -= u16::from(len);
        }
        unreachable!("day-of-year is always < 365")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::test_support::sample_world;
    use crate::types::{CommandError, WorldEvent};

    #[test]
    fn default_starts_at_1936_01_01_00_00_paused_speed3() {
        let c = GameClock::default();
        assert_eq!(c.tick, 0);
        assert!(c.paused);
        assert_eq!(c.speed, 3);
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

    fn advance(w: &mut crate::World, n: u32) -> Vec<WorldEvent> {
        w.apply_command(Command::AdvanceTicks(n), None)
            .unwrap()
            .events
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
    fn advance_rejects_too_large_and_leaves_world_untouched() {
        let mut w = sample_world();
        let err = w
            .apply_command(Command::AdvanceTicks(MAX_ADVANCE_TICKS + 1), None)
            .unwrap_err();
        assert!(matches!(
            err,
            CommandError::TickCountTooLarge {
                requested,
                max: MAX_ADVANCE_TICKS
            } if requested == MAX_ADVANCE_TICKS + 1
        ));
        assert_eq!(w.clock.tick, 0);
        // 上限ちょうどは許可。
        assert!(w
            .apply_command(Command::AdvanceTicks(MAX_ADVANCE_TICKS), None)
            .is_ok());
    }

    #[test]
    fn set_speed_validates_1_to_5_and_pause_commands_emit_events() {
        let mut w = sample_world();
        for bad in [0u8, 6, 255] {
            assert!(matches!(
                w.apply_command(Command::SetSpeed(bad), None),
                Err(CommandError::InvalidSpeed(s)) if s == bad
            ));
        }
        assert_eq!(w.clock.speed, 3);
        let r = w.apply_command(Command::SetSpeed(5), None).unwrap();
        assert_eq!(r.events, vec![WorldEvent::SpeedChanged { speed: 5 }]);
        assert_eq!(w.clock.speed, 5);
        // 同値は無変更 (イベントなし)。
        let r = w.apply_command(Command::SetSpeed(5), None).unwrap();
        assert!(r.events.is_empty());

        assert!(w.clock.paused);
        let r = w.apply_command(Command::SetPaused(false), None).unwrap();
        assert_eq!(r.events, vec![WorldEvent::PauseChanged { paused: false }]);
        let r = w.apply_command(Command::SetPaused(false), None).unwrap();
        assert!(r.events.is_empty());
        let r = w.apply_command(Command::TogglePause, None).unwrap();
        assert_eq!(r.events, vec![WorldEvent::PauseChanged { paused: true }]);
        assert!(w.clock.paused);
        let r = w.apply_command(Command::TogglePause, None).unwrap();
        assert_eq!(r.events, vec![WorldEvent::PauseChanged { paused: false }]);
        // 一時停止中でも AdvanceTicks は適用できる / 時間系コマンドは dirty を立てない。
        w.lookup_dirty = false;
        w.id_texture_dirty = false;
        w.apply_command(Command::SetPaused(true), None).unwrap();
        w.apply_command(Command::AdvanceTicks(3), None).unwrap();
        assert_eq!(w.clock.tick, 3);
        assert!(!w.lookup_dirty && !w.id_texture_dirty);
    }
}
