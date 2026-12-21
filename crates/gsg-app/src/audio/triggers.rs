//! 効果音を鳴らすきっかけ。`GsgApp` の操作と `WorldEvent` を `Sfx` に対応づけるだけで、`World` は読むだけ。
//!
//! - 自分の操作 (UI のタップ・命令・拒否) と、自陣営に関わる出来事だけ。観戦 (`player == None`) では出来事・命令の音は鳴らない。
//! - 連打の抑制は `Audio::play` (同じ音の最短間隔・1 フレームの上限) に任せる。

use gsg_core::WorldEvent;

use super::Sfx;
use crate::session::Phase;
use crate::GsgApp;

impl GsgApp {
    /// 自分の操作の音を鳴らす。陣営選択のあいだと、操作する陣営があるときだけ (観戦では鳴らさない)。
    pub(crate) fn ui_sfx(&mut self, sfx: Sfx) {
        if self.phase == Phase::NationSelect || self.player.is_some() {
            self.audio.play(sfx);
        }
    }

    /// 出来事に対応する音 (自陣営に関わるものだけ)。
    pub(crate) fn event_sfx(&self, e: &WorldEvent) -> Option<Sfx> {
        let side = |r| self.is_player_side(r);
        match *e {
            WorldEvent::WarDeclared { a, b } if side(a) || side(b) => Some(Sfx::War),
            WorldEvent::WarEnded { a, b } if side(a) || side(b) => Some(Sfx::Peace),
            WorldEvent::PeaceProposed { to, .. } if side(to) => Some(Sfx::Bell),
            // 自分が出した提案を相手 (AI) に断られた。
            WorldEvent::PeaceAnswered { from, accepted: false, .. } if side(from) => Some(Sfx::Refused),
            // M6: 同盟の提案が来た・提案を断られた (自分の拒否では鳴らさない)・同盟が成った・同盟国に破棄された・自陣営への包囲網ができた。
            WorldEvent::AllianceProposed { to, .. } if side(to) => Some(Sfx::Bell),
            WorldEvent::AllianceAnswered { from, accepted: false, .. } if side(from) => Some(Sfx::Refused),
            WorldEvent::AllianceFormed { a, b } if side(a) || side(b) => Some(Sfx::Peace),
            WorldEvent::AllianceBroken { a, b, by } if (side(a) || side(b)) && !side(by) => Some(Sfx::Refused),
            WorldEvent::CoalitionJoined { target, .. } if side(target) => Some(Sfx::Bell),
            WorldEvent::BattleStarted { .. } if self.event_relevant(e) => Some(Sfx::Battle),
            WorldEvent::ProvinceControllerChanged { old_controller, new_controller, .. } => {
                if side(old_controller) && !side(new_controller) && new_controller.0 != 0 {
                    Some(Sfx::Loss)
                } else if side(new_controller) && !side(old_controller) {
                    Some(Sfx::Capture)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// `report_tick_events` の頭で呼ぶ。events の順に鳴らす (同じ音の連打・1 フレームの上限は `Audio` が抑える)。
    pub(crate) fn play_event_sounds(&mut self, events: &[WorldEvent]) {
        if self.player.is_none() {
            return;
        }
        let sounds: Vec<(Sfx, bool)> = events
            .iter()
            .filter_map(|e| self.event_sfx(e).map(|s| (s, matches!(e, WorldEvent::AllianceBroken { .. }))))
            .collect();
        // 講和と同じ処理で占領地が元の持ち主へ戻る音 (占領・喪失) は、和音のあとに重ねない。
        let peace = sounds.iter().any(|(s, _)| *s == Sfx::Peace);
        // 三角同盟の自動参戦で同盟が解消されるときは、宣戦の角笛 (War) に低い 2 音 (Refused) を重ねない。
        let war = sounds.iter().any(|(s, _)| *s == Sfx::War);
        for (sfx, from_break) in sounds {
            let covered_by_peace = peace && matches!(sfx, Sfx::Capture | Sfx::Loss);
            let covered_by_war = war && from_break && sfx == Sfx::Refused;
            if !covered_by_peace && !covered_by_war {
                self.audio.play(sfx);
            }
        }
    }

    /// 終局の音。勝ったら勝利、負けたら敗北、観戦は鳴らさない。
    pub(crate) fn play_end_jingle(&mut self) {
        use crate::ui::outcome::{classify, Stance};
        let Some(outcome) = self.world.match_outcome().copied() else { return };
        match classify(&self.world, Some(&outcome), self.player, &self.territory()).stance {
            Stance::Win => self.audio.play(Sfx::Victory),
            Stance::Loss => self.audio.play(Sfx::Defeat),
            Stance::Spectator => false,
        };
    }
}
