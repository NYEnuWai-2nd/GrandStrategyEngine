//! ゲーム内コマンドと [`World::apply_command`]。

use std::path::Path;

use crate::clock::{GameClock, MAX_ADVANCE_TICKS, MAX_SPEED, MIN_SPEED};
use crate::types::{CommandError, CountryId, MapMode, ProvinceId, StateId, WorldEvent};
use crate::world::World;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    SetOwner {
        state: StateId,
        country: CountryId,
    },
    SetController {
        province: ProvinceId,
        country: CountryId,
    },
    Annex {
        target: CountryId,
        by: CountryId,
    },
    SetMapMode(MapMode),
    ReloadData,
    /// `n` ティック進める (日・月境界イベントを発行)。一時停止中でも適用できる。
    AdvanceTicks(u32),
    /// 速度 `1..=5`。
    SetSpeed(u8),
    SetPaused(bool),
    TogglePause,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandResult {
    pub events: Vec<WorldEvent>,
    pub message: String,
}

impl World {
    fn check_state(&self, id: StateId) -> Result<(), CommandError> {
        if id.0 == 0 {
            Err(CommandError::ReservedState)
        } else if self.state(id).is_none() {
            Err(CommandError::UnknownState(id))
        } else {
            Ok(())
        }
    }

    fn check_province(&self, id: ProvinceId) -> Result<(), CommandError> {
        if id.0 == 0 {
            Err(CommandError::ReservedProvince)
        } else if self.province(id).is_none() {
            Err(CommandError::UnknownProvince(id))
        } else {
            Ok(())
        }
    }

    fn check_country(&self, id: CountryId) -> Result<(), CommandError> {
        if id.0 == 0 {
            Err(CommandError::ReservedCountry)
        } else if self.country(id).is_none() {
            Err(CommandError::UnknownCountry(id))
        } else {
            Ok(())
        }
    }

    fn country_label(&self, id: CountryId) -> String {
        self.country(id)
            .map_or_else(|| id.to_string(), |c| format!("{} ({})", c.name, c.tag))
    }

    /// コマンドを適用する。失敗時は `self` を変更しない。
    ///
    /// `assets_dir` は [`Command::ReloadData`] でのみ使用する。
    pub fn apply_command(
        &mut self,
        cmd: Command,
        assets_dir: Option<&Path>,
    ) -> Result<CommandResult, CommandError> {
        match cmd {
            Command::SetOwner { state, country } => self.cmd_set_owner(state, country),
            Command::SetController { province, country } => {
                self.cmd_set_controller(province, country)
            }
            Command::Annex { target, by } => self.cmd_annex(target, by),
            Command::SetMapMode(mode) => {
                self.map_mode = mode;
                self.lookup_dirty = true;
                Ok(CommandResult {
                    events: vec![WorldEvent::MapModeChanged { mode }],
                    message: format!("マップモードを {} に変更しました", mode.as_str()),
                })
            }
            Command::ReloadData => {
                let dir = assets_dir.ok_or(CommandError::AssetsDirRequired)?;
                let events = self.reload_from_dir(dir)?;
                Ok(CommandResult {
                    events,
                    message: "データを再読み込みしました".to_string(),
                })
            }
            Command::AdvanceTicks(n) => self.cmd_advance_ticks(n),
            Command::SetSpeed(speed) => self.cmd_set_speed(speed),
            Command::SetPaused(paused) => Ok(self.set_paused(paused)),
            Command::TogglePause => {
                let paused = !self.clock.paused;
                Ok(self.set_paused(paused))
            }
        }
    }

    // 時間系コマンドは描画色を変えないため dirty フラグは立てない。
    fn cmd_advance_ticks(&mut self, n: u32) -> Result<CommandResult, CommandError> {
        if n > MAX_ADVANCE_TICKS {
            return Err(CommandError::TickCountTooLarge {
                requested: n,
                max: MAX_ADVANCE_TICKS,
            });
        }
        if n == 0 {
            return Ok(CommandResult {
                events: Vec::new(),
                message: "0 ティック (変更なし)".to_string(),
            });
        }
        let old_days = self.clock.total_days();
        self.clock.tick = self.clock.tick.saturating_add(u64::from(n));
        let new_days = self.clock.total_days();

        let mut events = Vec::new();
        for d in (old_days + 1)..=new_days {
            let (year, month, day) = GameClock::days_to_ymd(self.clock.start_year, d);
            events.push(WorldEvent::DayChanged { year, month, day });
            if day == 1 {
                events.push(WorldEvent::MonthChanged { year, month });
            }
        }
        events.push(WorldEvent::TickAdvanced {
            tick: self.clock.tick,
        });
        Ok(CommandResult {
            events,
            message: format!(
                "{} ティック進めました → {}",
                n,
                self.clock.format_datetime()
            ),
        })
    }

    fn cmd_set_speed(&mut self, speed: u8) -> Result<CommandResult, CommandError> {
        if !(MIN_SPEED..=MAX_SPEED).contains(&speed) {
            return Err(CommandError::InvalidSpeed(speed));
        }
        if self.clock.speed == speed {
            return Ok(CommandResult {
                events: Vec::new(),
                message: format!("速度は既に {speed} です (変更なし)"),
            });
        }
        self.clock.speed = speed;
        Ok(CommandResult {
            events: vec![WorldEvent::SpeedChanged { speed }],
            message: format!("速度を {speed} に変更しました"),
        })
    }

    fn set_paused(&mut self, paused: bool) -> CommandResult {
        if self.clock.paused == paused {
            return CommandResult {
                events: Vec::new(),
                message: format!(
                    "既に{}です (変更なし)",
                    if paused { "一時停止中" } else { "再生中" }
                ),
            };
        }
        self.clock.paused = paused;
        CommandResult {
            events: vec![WorldEvent::PauseChanged { paused }],
            message: if paused { "一時停止しました" } else { "再生を開始しました" }.to_string(),
        }
    }

    fn cmd_set_owner(
        &mut self,
        state: StateId,
        country: CountryId,
    ) -> Result<CommandResult, CommandError> {
        self.check_state(state)?;
        self.check_country(country)?;

        let old_owner = self.states[state.0 as usize].owner;
        if old_owner == country {
            return Ok(CommandResult {
                events: Vec::new(),
                message: format!(
                    "ステート {} は既に {} の所有です (変更なし)",
                    self.states[state.0 as usize].name,
                    self.country_label(country)
                ),
            });
        }

        let mut events = vec![WorldEvent::StateOwnerChanged {
            state,
            old_owner,
            new_owner: country,
        }];
        let st = &mut self.states[state.0 as usize];
        st.owner = country;
        // 旧所有国が占領していたプロヴィンスのみ連動。第三国占領中は維持する。
        for pid in &st.provinces {
            let prov = &mut self.provinces[pid.0 as usize];
            if prov.controller == old_owner {
                prov.controller = country;
                events.push(WorldEvent::ProvinceControllerChanged {
                    province: prov.id,
                    old_controller: old_owner,
                    new_controller: country,
                });
            }
        }
        self.lookup_dirty = true;

        let linked = events.len() - 1;
        Ok(CommandResult {
            message: format!(
                "ステート {} の所有国を {} → {} に変更しました (連動したプロヴィンス: {})",
                self.states[state.0 as usize].name,
                self.country_label(old_owner),
                self.country_label(country),
                linked
            ),
            events,
        })
    }

    fn cmd_set_controller(
        &mut self,
        province: ProvinceId,
        country: CountryId,
    ) -> Result<CommandResult, CommandError> {
        self.check_province(province)?;
        self.check_country(country)?;

        let prov = &mut self.provinces[province.0 as usize];
        let old_controller = prov.controller;
        if old_controller == country {
            return Ok(CommandResult {
                events: Vec::new(),
                message: format!("プロヴィンス {} は既に占領済みです (変更なし)", prov.name),
            });
        }
        prov.controller = country;
        let name = prov.name.clone();
        self.lookup_dirty = true;
        Ok(CommandResult {
            events: vec![WorldEvent::ProvinceControllerChanged {
                province,
                old_controller,
                new_controller: country,
            }],
            message: format!(
                "プロヴィンス {} の占領国を {} → {} に変更しました",
                name,
                self.country_label(old_controller),
                self.country_label(country)
            ),
        })
    }

    fn cmd_annex(
        &mut self,
        target: CountryId,
        by: CountryId,
    ) -> Result<CommandResult, CommandError> {
        self.check_country(target)?;
        self.check_country(by)?;
        if target == by {
            return Err(CommandError::SameCountry(target));
        }

        let mut states_transferred = 0;
        for st in self.states.iter_mut().filter(|s| s.owner == target) {
            st.owner = by;
            states_transferred += 1;
        }
        let mut provinces_transferred = 0;
        for prov in self.provinces.iter_mut().filter(|p| p.controller == target) {
            prov.controller = by;
            provinces_transferred += 1;
        }
        self.lookup_dirty = true;

        Ok(CommandResult {
            message: format!(
                "{} が {} を併合しました (ステート {} / プロヴィンス {})",
                self.country_label(by),
                self.country_label(target),
                states_transferred,
                provinces_transferred
            ),
            events: vec![WorldEvent::CountryAnnexed {
                target,
                by,
                states_transferred,
                provinces_transferred,
            }],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_world;

    #[test]
    fn set_owner_links_controller_but_keeps_third_party_occupation() {
        let mut w = sample_world();
        // 州1 = {P1, P2}、AAA(1) 所有。P2 は BBB(2) が占領中。
        w.provinces[2].controller = CountryId(2);
        w.lookup_dirty = false;
        let r = w
            .apply_command(
                Command::SetOwner {
                    state: StateId(1),
                    country: CountryId(3),
                },
                None,
            )
            .unwrap();
        assert_eq!(w.states[1].owner, CountryId(3));
        assert_eq!(w.provinces[1].controller, CountryId(3)); // 連動
        assert_eq!(w.provinces[2].controller, CountryId(2)); // 占領維持
        assert!(w.lookup_dirty);
        assert_eq!(r.events.len(), 2);
        assert_eq!(
            r.events[0],
            WorldEvent::StateOwnerChanged {
                state: StateId(1),
                old_owner: CountryId(1),
                new_owner: CountryId(3)
            }
        );
    }

    #[test]
    fn set_owner_validation() {
        let mut w = sample_world();
        let e = |w: &mut World, s, c| {
            w.apply_command(
                Command::SetOwner {
                    state: StateId(s),
                    country: CountryId(c),
                },
                None,
            )
            .unwrap_err()
        };
        assert!(matches!(e(&mut w, 0, 1), CommandError::ReservedState));
        assert!(matches!(e(&mut w, 9, 1), CommandError::UnknownState(_)));
        assert!(matches!(e(&mut w, 1, 0), CommandError::ReservedCountry));
        assert!(matches!(e(&mut w, 1, 9), CommandError::UnknownCountry(_)));
        // 失敗時は無変更
        assert_eq!(w.states[1].owner, CountryId(1));
    }

    #[test]
    fn set_controller() {
        let mut w = sample_world();
        w.lookup_dirty = false;
        let r = w
            .apply_command(
                Command::SetController {
                    province: ProvinceId(1),
                    country: CountryId(2),
                },
                None,
            )
            .unwrap();
        assert_eq!(w.provinces[1].controller, CountryId(2));
        assert!(w.lookup_dirty);
        assert_eq!(r.events.len(), 1);
        assert!(matches!(
            w.apply_command(
                Command::SetController {
                    province: ProvinceId(0),
                    country: CountryId(2)
                },
                None
            ),
            Err(CommandError::ReservedProvince)
        ));
        assert!(matches!(
            w.apply_command(
                Command::SetController {
                    province: ProvinceId(1),
                    country: CountryId(0)
                },
                None
            ),
            Err(CommandError::ReservedCountry)
        ));
    }

    #[test]
    fn annex() {
        let mut w = sample_world();
        // P1 は AAA 所有だが BBB が占領、P3 は BBB 所有。BBB(2) を CCC(3) が併合。
        w.provinces[1].controller = CountryId(2);
        let r = w
            .apply_command(
                Command::Annex {
                    target: CountryId(2),
                    by: CountryId(3),
                },
                None,
            )
            .unwrap();
        assert_eq!(w.states[2].owner, CountryId(3));
        assert_eq!(w.provinces[1].controller, CountryId(3));
        assert_eq!(w.provinces[3].controller, CountryId(3));
        assert_eq!(
            r.events,
            vec![WorldEvent::CountryAnnexed {
                target: CountryId(2),
                by: CountryId(3),
                states_transferred: 1,
                provinces_transferred: 2
            }]
        );
        assert!(matches!(
            w.apply_command(
                Command::Annex {
                    target: CountryId(1),
                    by: CountryId(1)
                },
                None
            ),
            Err(CommandError::SameCountry(_))
        ));
        assert!(matches!(
            w.apply_command(
                Command::Annex {
                    target: CountryId(0),
                    by: CountryId(1)
                },
                None
            ),
            Err(CommandError::ReservedCountry)
        ));
    }

    #[test]
    fn map_mode_and_reload_requires_dir() {
        let mut w = sample_world();
        w.lookup_dirty = false;
        let r = w
            .apply_command(Command::SetMapMode(MapMode::State), None)
            .unwrap();
        assert_eq!(w.map_mode, MapMode::State);
        assert!(w.lookup_dirty);
        assert_eq!(
            r.events,
            vec![WorldEvent::MapModeChanged {
                mode: MapMode::State
            }]
        );
        assert!(matches!(
            w.apply_command(Command::ReloadData, None),
            Err(CommandError::AssetsDirRequired)
        ));
    }
}
