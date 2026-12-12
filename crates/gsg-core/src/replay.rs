//! リプレイログ [`ReplayLog`] と再生 [`ReplayLog::run`]、記録ヘルパー [`ReplayRecorder`]。
//!
//! # 適用タイミング
//! エントリ `tick = T` は `clock.tick == T` の時点、その tick の `step()` より **前** に適用する。
//! `T == end_tick` のエントリは `end_tick` 到達後に `step()` を呼ばずに適用し、その後で
//! `end_state_hash` を取る (`--ticks 0 --cmd "setowner ..."` が意味を持つ)。
//!
//! # JSON
//! `u64` のハッシュは JSON の数値精度 (IEEE 754 double) で壊れないよう `"0x"` + 16 桁の
//! 16 進文字列で書く。`seed` / tick は serde_json が `u64` を正確に扱うので数値のまま。
//!
//! ```json
//! {
//!   "format_version": 1,
//!   "data_hash": "0x1234abcd5678ef90",
//!   "seed": 0,
//!   "start_tick": 0,
//!   "commands": [
//!     { "tick": 0, "cmd": { "kind": "set_owner", "state": 6, "realm": 2 } },
//!     { "tick": 24, "cmd": { "kind": "set_parent", "realm": 3, "parent": null } }
//!   ],
//!   "end_tick": 48,
//!   "end_state_hash": "0x0fedcba987654321"
//! }
//! ```

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::command::{CommandResult, SimCommand};
use crate::types::CommandError;
use crate::world::World;

/// 現行のリプレイログ形式。
pub const REPLAY_FORMAT_VERSION: u32 = 1;

/// ハッシュの表示形式 (`0x` + 16 桁の小文字 16 進)。コンソール・CLI・リプレイ JSON で共通。
pub fn format_hash(value: u64) -> String {
    format!("0x{value:016x}")
}

/// [`format_hash`] の逆。`0x` / `0X` 接頭辞必須、1〜16 桁の 16 進 (大文字小文字は問わない)。
pub fn parse_hash(text: &str) -> Option<u64> {
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    if digits.is_empty() || digits.len() > 16 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// `u64` ハッシュを `"0x..."` 文字列で (de)serialize する serde 補助。
pub(crate) mod hex_u64 {
    use serde::{de, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &u64, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::format_hash(*value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let text = String::deserialize(d)?;
        super::parse_hash(&text).ok_or_else(|| {
            de::Error::custom(format!(
                "ハッシュは \"0x\" + 1〜16 桁の 16 進文字列で書いてください / expected a hex hash string like \"0x0123456789abcdef\", got {text:?}"
            ))
        })
    }
}

/// 記録されたコマンド 1 件。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayEntry {
    /// 適用 tick (`clock.tick == tick` の時点、その tick の `step()` より前に適用)。
    pub tick: u64,
    pub cmd: SimCommand,
}

/// リプレイログ。成功したコマンドだけを記録する。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayLog {
    /// 形式バージョン ([`REPLAY_FORMAT_VERSION`])。
    pub format_version: u32,
    /// 記録時の `World::data_hash` (JSON では `"0x..."`)。
    #[serde(with = "hex_u64")]
    pub data_hash: u64,
    /// 記録開始時に `World::reseed` したシード。
    pub seed: u64,
    pub start_tick: u64,
    /// tick 昇順。同 tick 内は適用順。
    pub commands: Vec<ReplayEntry>,
    pub end_tick: u64,
    /// `end_tick` 到達後 (同 tick のコマンド適用後) の `World::state_hash` (JSON では `"0x..."`)。
    #[serde(with = "hex_u64")]
    pub end_state_hash: u64,
}

/// [`ReplayLog::run`] の成功結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayOutcome {
    pub end_tick: u64,
    pub end_state_hash: u64,
    /// 適用したコマンド数。
    pub applied: usize,
}

/// [`ReplayLog::run`] の失敗。
#[derive(Debug, Error)]
pub enum ReplayError {
    #[error(
        "未対応のリプレイ形式 {found} です (対応: {supported}) / unsupported replay format version"
    )]
    UnsupportedFormatVersion { found: u32, supported: u32 },
    #[error("リプレイの tick 範囲が不正です: start_tick {start_tick} > end_tick {end_tick} / invalid tick range")]
    InvalidTickRange { start_tick: u64, end_tick: u64 },
    #[error("リプレイログの commands[{index}] が不正です: {reason} / malformed replay log")]
    MalformedLog { index: usize, reason: String },
    #[error(
        "data_hash が一致しません: ログ {} / 現在 {} (アセットが記録時と異なります) / data hash mismatch",
        format_hash(*expected),
        format_hash(*actual)
    )]
    DataHashMismatch { expected: u64, actual: u64 },
    #[error("開始 tick が一致しません: ログ {expected} / 現在 {actual} / start tick mismatch")]
    StartTickMismatch { expected: u64, actual: u64 },
    #[error("tick {tick} の commands[{index}] が拒否されました: {error} / command rejected")]
    CommandRejected {
        tick: u64,
        index: usize,
        #[source]
        error: CommandError,
    },
    #[error(
        "end_state_hash が一致しません: 期待 {} / 実際 {} / state hash mismatch",
        format_hash(*expected),
        format_hash(*actual)
    )]
    StateHashMismatch { expected: u64, actual: u64 },
}

impl ReplayLog {
    /// 整形済み JSON 文字列。
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("ReplayLog は常に JSON 化できる")
    }

    /// JSON 文字列から読む (形式の検査は [`ReplayLog::validate`] / [`ReplayLog::run`] で行う)。
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text.trim_start_matches('\u{feff}'))
    }

    /// ログ自体の検査 (World に触れない)。破損したリプレイを黙って読み飛ばさない。
    ///
    /// - `format_version` が [`REPLAY_FORMAT_VERSION`] であること
    /// - `start_tick <= end_tick`
    /// - 各エントリが `start_tick <= tick <= end_tick` で、tick が昇順 (同 tick の連続は可)
    pub fn validate(&self) -> Result<(), ReplayError> {
        if self.format_version != REPLAY_FORMAT_VERSION {
            return Err(ReplayError::UnsupportedFormatVersion {
                found: self.format_version,
                supported: REPLAY_FORMAT_VERSION,
            });
        }
        if self.start_tick > self.end_tick {
            return Err(ReplayError::InvalidTickRange {
                start_tick: self.start_tick,
                end_tick: self.end_tick,
            });
        }
        let mut prev = self.start_tick;
        for (index, entry) in self.commands.iter().enumerate() {
            let reason = if entry.tick < self.start_tick {
                format!(
                    "tick {} が start_tick {} より前です",
                    entry.tick, self.start_tick
                )
            } else if entry.tick > self.end_tick {
                format!(
                    "tick {} が end_tick {} より後です",
                    entry.tick, self.end_tick
                )
            } else if entry.tick < prev {
                format!(
                    "tick {} が直前のエントリの tick {} より前です (昇順でない)",
                    entry.tick, prev
                )
            } else {
                prev = entry.tick;
                continue;
            };
            return Err(ReplayError::MalformedLog { index, reason });
        }
        Ok(())
    }

    /// リプレイを再生して `end_state_hash` を検証する (CLI とテストで共用)。
    ///
    /// 手順: ログ検査 → `data_hash` 一致 → `start_tick` 一致 → `reseed(seed)` →
    /// コマンドを挟みながら `end_tick` まで `step` → `end_state_hash` と比較。
    ///
    /// ログ検査・`data_hash`・`start_tick` の失敗では `world` を変更しない。
    /// それ以降の失敗 (`CommandRejected` / `StateHashMismatch`) では `world` は途中まで進んだ状態になる。
    pub fn run(world: &mut World, log: &ReplayLog) -> Result<ReplayOutcome, ReplayError> {
        log.validate()?;
        let actual = world.data_hash();
        if actual != log.data_hash {
            return Err(ReplayError::DataHashMismatch {
                expected: log.data_hash,
                actual,
            });
        }
        if world.clock.tick != log.start_tick {
            return Err(ReplayError::StartTickMismatch {
                expected: log.start_tick,
                actual: world.clock.tick,
            });
        }
        world.reseed(log.seed);

        let mut next = 0;
        loop {
            let tick = world.clock.tick;
            while let Some(entry) = log.commands.get(next).filter(|e| e.tick == tick) {
                world.apply_command(entry.cmd.clone()).map_err(|error| {
                    ReplayError::CommandRejected {
                        tick,
                        index: next,
                        error,
                    }
                })?;
                next += 1;
            }
            if tick >= log.end_tick {
                break;
            }
            world.step();
        }
        debug_assert_eq!(
            next,
            log.commands.len(),
            "validate 済みなので全エントリを消費する"
        );

        let actual = world.state_hash();
        if actual != log.end_state_hash {
            return Err(ReplayError::StateHashMismatch {
                expected: log.end_state_hash,
                actual,
            });
        }
        Ok(ReplayOutcome {
            end_tick: world.clock.tick,
            end_state_hash: actual,
            applied: next,
        })
    }
}

/// リプレイログの記録ヘルパー。
///
/// ```ignore
/// let mut rec = ReplayRecorder::start(&mut world, seed); // reseed(seed) する
/// rec.apply(&mut world, cmd)?;                            // 成功したものだけ記録
/// world.step();
/// let log = rec.finish(&world);                           // end_tick / end_state_hash を確定
/// ```
#[derive(Clone, Debug)]
pub struct ReplayRecorder {
    log: ReplayLog,
}

impl ReplayRecorder {
    /// 記録を開始する。`world.reseed(seed)` を行い、`data_hash` と開始 tick を控える
    /// (再生時の `reseed(seed)` と同じ PRNG 状態から始まることを保証するため)。
    pub fn start(world: &mut World, seed: u64) -> Self {
        world.reseed(seed);
        let start_tick = world.clock.tick;
        Self {
            log: ReplayLog {
                format_version: REPLAY_FORMAT_VERSION,
                data_hash: world.data_hash(),
                seed,
                start_tick,
                commands: Vec::new(),
                end_tick: start_tick,
                end_state_hash: 0,
            },
        }
    }

    /// 記録を開始する。[`ReplayRecorder::start`] と違い **reseed しない** (PRNG を現在の状態から続ける)。
    ///
    /// セーブデータからロードした World の続きを記録するとき用 (`gsg-cli run --load --replay-out`)。
    /// `start_tick` は現在の tick (セーブの tick)、`seed` は記録用の値でこの記録中の PRNG には使わない。
    /// [`ReplayLog::run`] は `start_tick` の一致と `reseed(seed)` を前提にするので、こうして記録した
    /// ログはそのままでは再生検証できない (セーブからの再生は今後の課題)。
    pub fn resume(world: &World, seed: u64) -> Self {
        let start_tick = world.clock.tick;
        Self {
            log: ReplayLog {
                format_version: REPLAY_FORMAT_VERSION,
                data_hash: world.data_hash(),
                seed,
                start_tick,
                commands: Vec::new(),
                end_tick: start_tick,
                end_state_hash: 0,
            },
        }
    }

    /// 現在の tick でコマンドを適用し、**成功したときだけ** 記録する。
    pub fn apply(
        &mut self,
        world: &mut World,
        cmd: SimCommand,
    ) -> Result<CommandResult, CommandError> {
        let result = world.apply_command(cmd.clone())?;
        self.log.commands.push(ReplayEntry {
            tick: world.clock.tick,
            cmd,
        });
        Ok(result)
    }

    /// 記録済みのエントリ。
    pub fn entries(&self) -> &[ReplayEntry] {
        &self.log.commands
    }

    /// 現在の tick を `end_tick`、現在の `state_hash` を `end_state_hash` として確定する。
    pub fn finish(mut self, world: &World) -> ReplayLog {
        self.log.end_tick = world.clock.tick;
        self.log.end_state_hash = world.state_hash();
        self.log
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::load_from_dir;
    use crate::test_support::{realm_tree_fixture, Fixture};
    use crate::types::{ProvinceId, RealmId, StateId};
    use crate::{MapMode, Pathfinder};

    fn world() -> World {
        load_from_dir(realm_tree_fixture().write()).unwrap()
    }

    fn set_owner(state: u16, realm: u16) -> SimCommand {
        SimCommand::SetOwner {
            state: StateId(state),
            realm: RealmId(realm),
        }
    }

    /// 決まったシナリオを走らせ、`checkpoint` tick ごとの state_hash と最終ログを返す。
    fn scripted_run(
        seed: u64,
        cmds: &[(u64, SimCommand)],
        ticks: u64,
        checkpoint: u64,
    ) -> (Vec<u64>, ReplayLog) {
        let mut w = world();
        let mut rec = ReplayRecorder::start(&mut w, seed);
        let mut hashes = Vec::new();
        let mut next = 0;
        loop {
            let tick = w.clock.tick;
            while let Some((_, cmd)) = cmds.get(next).filter(|(t, _)| *t == tick) {
                let _ = rec.apply(&mut w, cmd.clone());
                next += 1;
            }
            // PRNG を使うシミュレーション処理の代わり (M3a では実システムが無い)。
            if tick.is_multiple_of(5) {
                w.rng_mut().next_u64();
            }
            if tick.is_multiple_of(checkpoint) {
                hashes.push(w.state_hash());
            }
            if tick >= ticks {
                break;
            }
            w.step();
        }
        let log = rec.finish(&w);
        (hashes, log)
    }

    #[test]
    fn same_seed_and_commands_give_identical_checkpoint_hashes() {
        let cmds = [
            (0, set_owner(1, 2)),
            (
                10,
                SimCommand::SetController {
                    province: ProvinceId(3),
                    realm: RealmId(4),
                },
            ),
            (
                30,
                SimCommand::SetParent {
                    realm: RealmId(2),
                    parent: None,
                },
            ),
        ];
        let (a, _) = scripted_run(5, &cmds, 72, 24);
        let (b, _) = scripted_run(5, &cmds, 72, 24);
        assert_eq!(a.len(), 4);
        assert_eq!(a, b);

        // シードだけ変えると変わる。
        let (c, _) = scripted_run(6, &cmds, 72, 24);
        assert_ne!(a, c);
        assert!(
            a.iter().zip(&c).all(|(x, y)| x != y),
            "tick 0 から rng.state() が違う"
        );

        // コマンドを 1 つ変えると、それ以降が変わる。
        let mut cmds2 = cmds.clone();
        cmds2[1].1 = SimCommand::SetController {
            province: ProvinceId(3),
            realm: RealmId(1),
        };
        let (d, _) = scripted_run(5, &cmds2, 72, 24);
        assert_eq!(a[0], d[0]);
        assert_ne!(a[1..], d[1..]);
    }

    #[test]
    fn state_hash_covers_dynamic_state_only() {
        let mut w = world();
        let h0 = w.state_hash();
        assert_eq!(h0, w.clone().state_hash());

        // 非対象: マップモード切替・LUT 生成・経路探索・dirty フラグ。
        for mode in [MapMode::Country, MapMode::State, MapMode::Province] {
            let _ = w.build_lookup(mode);
        }
        let mut pf = Pathfinder::new();
        let _ = pf.find_path(w.adjacency(), ProvinceId(1), ProvinceId(3), |_| true);
        w.lookup_dirty = !w.lookup_dirty;
        w.id_texture_dirty = !w.id_texture_dirty;
        w.realms[1].name = "renamed".into();
        w.states[1].color = [1, 2, 3];
        assert_eq!(w.state_hash(), h0);

        // 対象: tick / rng / owner / controller (None を区別) / parent。
        let mut t = w.clone();
        t.step();
        assert_ne!(t.state_hash(), h0);
        let mut t = w.clone();
        t.rng_mut().next_u64();
        assert_ne!(t.state_hash(), h0);
        let mut t = w.clone();
        t.reseed(1);
        assert_ne!(t.rng().state(), w.rng().state());
        assert_ne!(t.state_hash(), h0);
        let mut t = w.clone();
        t.states[1].owner = RealmId(4);
        assert_ne!(t.state_hash(), h0);
        let mut t = w.clone();
        t.provinces[0].controller = Some(RealmId(0));
        assert_ne!(t.state_hash(), h0, "None と Some(0) を区別する");
        let mut t = w.clone();
        t.realms[4].parent = Some(RealmId(1));
        assert_ne!(t.state_hash(), h0);
    }

    #[test]
    fn data_hash_ignores_seed_and_rng_state() {
        let mut w = world();
        let d = w.data_hash();
        w.reseed(123);
        w.rng_mut().next_u64();
        w.step();
        assert_eq!(w.data_hash(), d);
    }

    #[test]
    fn record_save_load_and_replay_matches() {
        let cmds = [
            (0, set_owner(1, 2)),
            (0, set_owner(999, 2)), // 失敗 → 記録されない
            (
                12,
                SimCommand::Annex {
                    target: RealmId(3),
                    by: RealmId(4),
                },
            ),
            (
                48,
                SimCommand::SetParent {
                    realm: RealmId(2),
                    parent: None,
                },
            ), // end_tick と同 tick
        ];
        let (_, log) = scripted_run(77, &cmds, 48, 24);
        assert_eq!(log.commands.len(), 3, "失敗したコマンドは記録しない");
        assert_eq!(log.commands[2].tick, 48);
        assert_eq!((log.start_tick, log.end_tick, log.seed), (0, 48, 77));

        let json = log.to_json_pretty();
        assert!(json.contains(&format!(
            "\"data_hash\": \"{}\"",
            format_hash(log.data_hash)
        )));
        assert!(json.contains("\"kind\": \"set_owner\""));
        let loaded = ReplayLog::from_json(&json).unwrap();
        assert_eq!(loaded, log);

        // scripted_run は 5 tick ごとに PRNG を回しているので、再生では state_hash が一致しない。
        // コマンドだけのログを素直に記録し直して検証する。
        let mut w = world();
        let mut rec = ReplayRecorder::start(&mut w, 77);
        for (tick, cmd) in &cmds {
            while w.clock.tick < *tick {
                w.step();
            }
            let _ = rec.apply(&mut w, cmd.clone());
        }
        let log = rec.finish(&w);
        let log = ReplayLog::from_json(&log.to_json_pretty()).unwrap();

        let mut fresh = world();
        let out = ReplayLog::run(&mut fresh, &log).unwrap();
        assert_eq!(out.end_state_hash, log.end_state_hash);
        assert_eq!((out.end_tick, out.applied), (48, 3));
        // end_tick 上のエントリ (SetParent) が適用されている。
        assert_eq!(fresh.realms[2].parent, None);
        assert_eq!(fresh.clock.tick, 48);
    }

    #[test]
    fn end_tick_entry_is_applied_without_stepping() {
        // `--ticks 0 --cmd "setowner ..."` 相当。
        let mut w = world();
        let before = w.state_hash();
        let mut rec = ReplayRecorder::start(&mut w, 0);
        rec.apply(&mut w, set_owner(1, 4)).unwrap();
        let log = rec.finish(&w);
        assert_eq!((log.start_tick, log.end_tick), (0, 0));
        assert_ne!(log.end_state_hash, before);

        let mut fresh = world();
        let out = ReplayLog::run(&mut fresh, &log).unwrap();
        assert_eq!(out.end_tick, 0);
        assert_eq!(fresh.states[1].owner, RealmId(4));
    }

    #[test]
    fn data_change_is_detected_as_data_hash_mismatch() {
        let mut w = world();
        let rec = ReplayRecorder::start(&mut w, 0);
        let log = rec.finish(&w);
        let changed = Fixture {
            states: realm_tree_fixture()
                .states
                .replace("\"S2\"", "\"S2-renamed\""),
            ..realm_tree_fixture()
        };
        let mut other = load_from_dir(changed.write()).unwrap();
        let before = other.state_hash();
        assert!(matches!(
            ReplayLog::run(&mut other, &log),
            Err(ReplayError::DataHashMismatch { .. })
        ));
        assert_eq!(other.state_hash(), before, "失敗時は world を変更しない");
    }

    #[test]
    fn start_tick_and_state_hash_mismatches_are_reported() {
        let mut w = world();
        let rec = ReplayRecorder::start(&mut w, 0);
        let log = rec.finish(&w);

        let mut advanced = world();
        advanced.step();
        assert!(matches!(
            ReplayLog::run(&mut advanced, &log),
            Err(ReplayError::StartTickMismatch {
                expected: 0,
                actual: 1
            })
        ));

        let mut bad = log.clone();
        bad.end_state_hash ^= 1;
        assert!(matches!(
            ReplayLog::run(&mut world(), &bad),
            Err(ReplayError::StateHashMismatch { .. })
        ));

        // シードが違えば再生後の state_hash は合わない。
        let mut wrong_seed = log.clone();
        wrong_seed.seed = 1;
        assert!(matches!(
            ReplayLog::run(&mut world(), &wrong_seed),
            Err(ReplayError::StateHashMismatch { .. })
        ));
    }

    #[test]
    fn rejected_command_in_log_is_reported() {
        let mut w = world();
        let rec = ReplayRecorder::start(&mut w, 0);
        let mut log = rec.finish(&w);
        log.end_tick = 2;
        log.commands.push(ReplayEntry {
            tick: 1,
            cmd: set_owner(1, 2),
        });
        log.commands.push(ReplayEntry {
            tick: 1,
            cmd: set_owner(999, 2),
        });
        assert!(matches!(
            ReplayLog::run(&mut world(), &log),
            Err(ReplayError::CommandRejected {
                tick: 1,
                index: 1,
                ..
            })
        ));
    }

    #[test]
    fn malformed_logs_are_rejected_before_touching_the_world() {
        let mut w = world();
        let mut base = ReplayRecorder::start(&mut w, 0).finish(&w);
        base.start_tick = 10;
        base.end_tick = 20;
        let entry = |tick| ReplayEntry {
            tick,
            cmd: set_owner(1, 2),
        };

        let cases: [(Vec<u64>, usize); 4] = [
            (vec![9], 0),          // start_tick より前
            (vec![10, 21], 1),     // end_tick より後
            (vec![12, 12, 11], 2), // 逆順
            (vec![10, 15, 20, 14], 3),
        ];
        for (ticks, bad_index) in cases {
            let mut log = base.clone();
            log.commands = ticks.iter().map(|&t| entry(t)).collect();
            let mut fresh = world();
            let before = fresh.state_hash();
            match ReplayLog::run(&mut fresh, &log) {
                Err(ReplayError::MalformedLog { index, .. }) => {
                    assert_eq!(index, bad_index, "{ticks:?}")
                }
                other => panic!("{ticks:?}: {other:?}"),
            }
            assert_eq!(fresh.state_hash(), before);
        }

        // 同 tick の連続・境界ちょうどは可。
        let mut ok = base.clone();
        ok.commands = [10, 10, 20, 20].iter().map(|&t| entry(t)).collect();
        assert!(ok.validate().is_ok());

        let mut inverted = base.clone();
        inverted.end_tick = 5;
        assert!(matches!(
            inverted.validate(),
            Err(ReplayError::InvalidTickRange { .. })
        ));
        let mut version = base.clone();
        version.format_version = 2;
        assert!(matches!(
            version.validate(),
            Err(ReplayError::UnsupportedFormatVersion { found: 2, .. })
        ));
    }

    #[test]
    fn hash_strings_round_trip_and_reject_bad_input() {
        for v in [0, 1, 0xdead_beef, u64::MAX] {
            let s = format_hash(v);
            assert_eq!(s.len(), 18);
            assert_eq!(parse_hash(&s), Some(v));
        }
        assert_eq!(format_hash(0xab), "0x00000000000000ab");
        assert_eq!(parse_hash("0XAB"), Some(0xab));
        for bad in [
            "",
            "0x",
            "ab",
            "0x+1",
            "0x00000000000000000",
            "0xg",
            "18446744073709551615",
        ] {
            assert_eq!(parse_hash(bad), None, "{bad}");
        }
        // JSON でハッシュを数値で書くとエラー (精度落ちを防ぐ)。
        let mut w = world();
        let log = ReplayRecorder::start(&mut w, 0).finish(&w);
        let json = log
            .to_json_pretty()
            .replace(&format!("\"{}\"", format_hash(log.data_hash)), "123");
        assert!(ReplayLog::from_json(&json).is_err());
    }

    #[test]
    fn sim_command_json_shape() {
        let cases = [
            (
                set_owner(6, 2),
                r#"{"kind":"set_owner","state":6,"realm":2}"#,
            ),
            (
                SimCommand::SetController {
                    province: ProvinceId(34),
                    realm: RealmId(1),
                },
                r#"{"kind":"set_controller","province":34,"realm":1}"#,
            ),
            (
                SimCommand::Annex {
                    target: RealmId(2),
                    by: RealmId(1),
                },
                r#"{"kind":"annex","target":2,"by":1}"#,
            ),
            (
                SimCommand::SetParent {
                    realm: RealmId(3),
                    parent: None,
                },
                r#"{"kind":"set_parent","realm":3,"parent":null}"#,
            ),
            (
                SimCommand::SetParent {
                    realm: RealmId(3),
                    parent: Some(RealmId(2)),
                },
                r#"{"kind":"set_parent","realm":3,"parent":2}"#,
            ),
        ];
        for (cmd, json) in cases {
            assert_eq!(serde_json::to_string(&cmd).unwrap(), json);
            assert_eq!(serde_json::from_str::<SimCommand>(json).unwrap(), cmd);
        }
        assert!(serde_json::from_str::<SimCommand>(r#"{"kind":"nuke","state":1}"#).is_err());
        assert!(
            serde_json::from_str::<SimCommand>(r#"{"kind":"annex","target":2,"by":1,"x":0}"#)
                .is_err()
        );
    }
}
