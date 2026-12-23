//! 対局の進行 (国選択 → プレイ → 終局)、セーブ / ロード、編成・宣戦・ユニット命令、通知ログ。
//!
//! 表示状態 (`Phase` / `EndScreen` / 選択 / メニュー / 通知) は `GsgApp` が持ち、`World` には持たせない。

use std::path::Path;

use eframe::egui;
use gsg_core::{
    CommandError, Fixed, PeaceTerms, ProvinceId, ProvinceKind, RealmId, SimCommand, ResourceId, UnitId, UnitTypeId,
    WorldEvent,
    ProjectCancelReason, ProjectTarget,
};

use crate::audio::{self, AudioSettings, Sfx};
use crate::ui::breakdown;
use crate::ui::inspect::{self, CardAction, CardMode, InspectPage};
use crate::ui::console::LogKind;
use crate::ui::diplomacy_map::MapView;
use crate::ui::guide::GuideAction;
use crate::ui::nation_view::{DipPage, NavAction};
use crate::ui::projects::{Action as ProjectAction, Page as ProjectPage};
use crate::ui::hud::{
    self, DevBar, InspectorAction, InspectorCtx, LandBar, LeftFocus, MapStripState, Notice, PlayerBar, ResourceBar,
    ToastAction, ToastView,
};
use crate::ui::screens::{
    self, ConfirmResult, DecisionAction, EndAction, EventAction, MenuAction, MenuCtx, NationAction, WebScenario,
};
use crate::ui::{self, theme, widgets, UiMode};

/// 終戦の通知に添える停戦の日数 (`（停戦 30 日）` / ` (truce 30 days)`)。停戦が無ければ空。
fn truce_note(days: Option<u64>) -> String {
    days.map(|d| ui::loc::tf("peace.notice.truce_days", "（停戦 {d} 日）", &[("d", &d.to_string())])).unwrap_or_default()
}

/// 講和・同盟の提案のトーストの末尾 (答えはカードで)。
fn peace_card_hint() -> String {
    ui::loc::t("peace.card_hint", "受諾・拒否は画面下のカード")
}
use crate::{event_note, saves, AppCommand, GsgApp};

/// 排他にするポップアップ (メニュー・外交・決定・履歴は常に 1 つだけ。インスペクトカードは圧縮レイアウトでだけ排他)。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Popup {
    Menu,
    Diplomacy,
    Decisions,
    /// M7d-1: 日数のかかる仕事の窓。
    Projects,
    Log,
    /// インスペクトカード (内訳・講和の見込み)。
    Breakdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    NationSelect,
    Playing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    DeclareWar(RealmId),
    /// M6: 同盟の破棄 (停戦と部隊の追放を伴うので確認する)。
    BreakAlliance(RealmId),
    /// M7d-1: 進行中の仕事をやめる (費用と進み具合を失うので確認する)。
    CancelProject { project: usize, target: gsg_core::ProjectTarget },
    Restart,
    /// 「ゲームを終了」: 承認されたら `quit_requested` を立て、`update_frame` が `ViewportCommand::Close` を送る。
    Quit,
}

/// 上中央トーストの状態 (表示開始・終了は `InputState::time` の秒)。
#[derive(Clone, Debug, PartialEq)]
pub struct ToastState {
    pub text: String,
    pub error: bool,
    pub expires: f64,
    pub kind: ToastKind,
}

/// トーストの種類。提案カードと同じ内容を知らせるトーストは、カードが出ているあいだ重ねない
/// (文面の一致ではなく、この種類で判定する)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastKind {
    #[default]
    None,
    /// 講和の提案 (カード = `ui::peace::proposal_card`)。
    PeaceCard,
    /// 同盟の提案 (カード = `ui::diplomacy::proposal_card`)。
    AllianceCard,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EndScreen {
    #[default]
    None,
    Shown,
    Dismissed,
    PlayerDefeated,
    PlayerDefeatedDismissed,
    /// 決着のあとに続けて遊び、勝者が陸地の 100% を支配した (一度だけ出す「完全制圧」の祝い。
    /// 決着の事実 (`World::match_outcome`) は変わらない)。
    Conquest,
    /// 完全制圧を済ませた (または決着の時点で完全制圧だった) あと。もう出さない。
    ConquestDismissed,
}

pub const NOTICE_CAP: usize = 64;

impl GsgApp {
    // ---- 通知 ----

    pub(crate) fn push_notice(&mut self, text: impl Into<String>, error: bool, minor: bool) {
        self.push_notice_with_kind(text, error, minor, ToastKind::None);
    }

    /// `push_notice` に、トーストの種類 (提案カードと重ねないための目印) を添えたもの。
    pub(crate) fn push_notice_with_kind(&mut self, text: impl Into<String>, error: bool, minor: bool, kind: ToastKind) {
        let notice = Notice {
            stamp: ui::stamp(&self.world),
            text: text.into(),
            error,
            tick: self.world.clock().tick,
            minor,
        };
        if self.notices.len() >= NOTICE_CAP {
            self.notices.pop_front();
        }
        // トーストに出すのは「エラー、または自分に関わる (minor でない) 通知」だけ。
        if error || !minor {
            self.toast_pending = Some((notice.text.clone(), error, kind));
        }
        self.notices.push_back(notice);
    }

    pub(crate) fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.push_notice(text, error, false);
        // 命令の拒否・失敗のトースト (自分の操作への返事) には低い 2 音。出来事の通知 (`push_notice`) は別の音で知らせる。
        if error {
            self.ui_sfx(Sfx::Refused);
        }
    }

    #[cfg(test)]
    pub(crate) fn last_notice(&self) -> Option<&Notice> {
        self.notices.back()
    }

    // ---- 操作する陣営 ----

    pub(crate) fn is_player_side(&self, realm: RealmId) -> bool {
        self.player.is_some_and(|p| self.world.same_top_realm(p, realm))
    }

    pub(crate) fn can_command_unit(&self, unit: UnitId) -> bool {
        self.world
            .unit(unit)
            .is_some_and(|u| self.ui_mode.is_developer() || self.is_player_side(u.owner))
    }

    pub(crate) fn top_realms(&self) -> Vec<RealmId> {
        self.world
            .realms
            .iter()
            .filter(|r| r.id.0 != 0 && r.parent.is_none())
            .map(|r| r.id)
            .collect()
    }

    pub(crate) fn find_top_realm(&self, tag: &str) -> Option<RealmId> {
        let id = self
            .world
            .realm_by_tag(tag)
            .or_else(|| self.world.realm_by_tag(&tag.to_uppercase()))
            .filter(|r| r.0 != 0)?;
        Some(self.world.top_realm(id))
    }

    pub(crate) fn assign_player(&mut self, player: Option<RealmId>) {
        let side = player.map(|p| self.world.top_realm(p));
        let ids: Vec<RealmId> = self.world.realms.iter().filter(|r| r.id.0 != 0).map(|r| r.id).collect();
        for id in ids {
            let want_ai = side.is_none_or(|s| self.world.top_realm(id) != s);
            if self.world.is_ai(id) != want_ai {
                let _ = self.apply_sim(SimCommand::SetRealmAi { realm: id, enabled: want_ai });
            }
        }
        self.player = side;
        self.move_pick = false;
        self.player_units.clear();
    }

    /// プレイヤー陣営の全陸プロヴィンスを画面に収めるようカメラを寄せる。
    pub(crate) fn focus_realm_camera(&mut self, realm: RealmId) {
        let anchors = crate::ui::anchors::display_anchors(&self.world);
        let mut min_u = f32::INFINITY;
        let mut max_u = f32::NEG_INFINITY;
        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        for p in &self.world.provinces {
            if p.id.0 == 0 || p.kind != ProvinceKind::Land {
                continue;
            }
            let held = p
                .controller
                .is_some_and(|c| self.world.same_top_realm(realm, c));
            if !held {
                continue;
            }
            if let Some(uv) = anchors.get(p.id) {
                if uv[0].is_finite() && uv[1].is_finite() {
                    min_u = min_u.min(uv[0]);
                    max_u = max_u.max(uv[0]);
                    min_v = min_v.min(uv[1]);
                    max_v = max_v.max(uv[1]);
                }
            }
        }
        if min_u.is_finite() {
            self.camera.center_on([(min_u + max_u) * 0.5, (min_v + max_v) * 0.5]);
            let span = (max_u - min_u).max(max_v - min_v).max(0.15);
            self.camera.zoom = (0.72 / span).clamp(1.5, 2.2);
        }
    }

    pub(crate) fn begin_match(&mut self, player: Option<RealmId>) {
        // M4b-2: 対局の開始からリプレイを記録する (陣営の割り当ても記録に入れる)。
        self.start_replay();
        self.assign_player(player);
        self.phase = Phase::Playing;
        self.mute_bell_for_restored_event();
        self.tick_driver.paused = true;
        self.selected = ProvinceId(0);
        self.diplomacy_pick = None;
        self.diplomacy_scene.invalidate();
        self.selection.clear();
        self.army_panel_open = false;
        self.diplomacy_nav.close();
        self.project_nav.close();
        self.inspect.reset();
        self.end_screen = EndScreen::None;
        self.share_card = None;
        // M5c: 初回だけ操作ガイドを出す (観戦・画面キャプチャでは出さない)。
        self.guide.page = None;
        if self.player.is_some() && !self.guide.seen && self.capture.is_none() {
            self.open_guide();
        }
        if let Some(side) = self.player {
            self.focus_realm_camera(side);
        } else {
            self.camera.reset();
        }
        let text = match self.player.and_then(|p| self.world.realm(p)) {
            Some(r) => ui::loc::tf("session.started", "{realm}で対局を開始しました", &[("realm", &ui::loc::realm_name_of(r))]),
            None => ui::loc::t("session.started_spectate", "観戦を開始しました (全陣営を AI が担当します)"),
        };
        // 操作ガイドを出したときは、開始の通知を履歴にだけ残す (844×390 ではトーストがカードの見出しに重なるため)。
        let minor = self.guide.page.is_some();
        self.push_notice(text, false, minor);
    }

    fn infer_player(&mut self) {
        let humans: Vec<RealmId> = self.top_realms().into_iter().filter(|&r| !self.world.is_ai(r)).collect();
        match humans.as_slice() {
            [only] => self.player = Some(*only),
            [] => self.player = None,
            _ => {
                if self.player.is_some_and(|p| !humans.contains(&self.world.top_realm(p))) {
                    self.player = None;
                }
            }
        }
    }

    // ---- 終局 ----

    /// プレイヤー陣営が脱落したか (勝利条件が有効なシナリオのみ)。
    ///
    /// 脱落の判定 (陸地 0 かつ部隊 0) はコアの `World::is_realm_eliminated` に一元化されており、
    /// コアは日次処理で初めて満たした陣営に `RealmEliminated` を出して印を残す。ここではその印
    /// (`World::eliminated_realms`。`WorldSave` にも入る) を見るので、敗北画面はイベントと同じ時点
    /// (その日の日次処理) で出て、ロード後も同じ判定になる。
    pub(crate) fn is_player_eliminated(&self) -> bool {
        let Some(p) = self.player else {
            return false;
        };
        if self.phase != Phase::Playing || self.world.scenario().rules.victory_land_ratio.is_none() {
            return false;
        }
        self.world.eliminated_realms().contains(&self.world.top_realm(p))
    }

    /// 全土 (陸地の 100%) の呼び名。
    pub(crate) fn territory(&self) -> String {
        ui::outcome::territory_label(self.assets_dir.as_deref())
    }

    /// 終局画面を閉じて続行する。決着の時点で (または既に) 完全制圧なら、祝いも済んだことにする。
    pub(crate) fn dismiss_end_screen(&mut self) {
        self.end_screen = if ui::outcome::total_conqueror(&self.world).is_some() {
            EndScreen::ConquestDismissed
        } else {
            EndScreen::Dismissed
        };
    }

    pub(crate) fn check_match_end(&mut self) {
        if self.world.match_outcome().is_some() {
            if matches!(self.end_screen, EndScreen::Dismissed) {
                if let Some(side) = ui::outcome::total_conqueror(&self.world) {
                    self.begin_conquest(side);
                }
            } else if !matches!(
                self.end_screen,
                EndScreen::Shown | EndScreen::Conquest | EndScreen::ConquestDismissed
            ) {
                self.end_screen = EndScreen::Shown;
                self.tick_driver.paused = true;
                self.play_end_jingle();
            }
        } else if self.end_screen == EndScreen::None && self.is_player_eliminated() {
            self.end_screen = EndScreen::PlayerDefeated;
            self.tick_driver.paused = true;
            if let Some(p) = self.player {
                let name = ui::realm_display(&self.world, p, self.ui_mode);
                // 拒否の音 (`notify`) ではなく、敗北のジングルだけを鳴らす。
                self.push_notice(ui::loc::tf("session.eliminated", "{name}はすべての領土と部隊を失い、滅亡しました", &[("name", &name)]), true, false);
                self.audio.play(Sfx::Defeat);
            }
        }
    }

    /// 決着のあとに続けて、`side` が陸地の 100% を支配した。一度だけ「完全制圧」を伝える (決着の事実は変えない)。
    /// 操作中の陣営が勝者側か観戦なら祝いの画面を、負けた側ならトーストだけにする。
    fn begin_conquest(&mut self, side: RealmId) {
        let name = ui::realm_display(&self.world, side, self.ui_mode);
        let text = ui::loc::tf("session.conquest", "{name}が{territory}を統一しました（完全制圧）", &[("name", &name), ("territory", &self.territory())]);
        let celebrate = self.player.is_none_or(|p| self.world.same_top_realm(p, side));
        self.console.push(LogKind::Success, text.clone());
        self.notify(text, false);
        if celebrate {
            self.end_screen = EndScreen::Conquest;
            self.tick_driver.paused = true;
            if self.player.is_some() {
                self.audio.play(Sfx::Victory);
            }
        } else {
            self.end_screen = EndScreen::ConquestDismissed;
        }
    }

    pub(crate) fn modal_active(&self) -> bool {
        self.phase == Phase::NationSelect
            || matches!(self.end_screen, EndScreen::Shown | EndScreen::PlayerDefeated | EndScreen::Conquest)
            || self.share_card.is_some()
            || self.confirm.is_some()
    }

    /// ロード・やり直し・対局開始の直後に呼ぶ: そのとき既に待っている出来事の窓では、ベルを鳴らさない。
    /// 保留中の全件を覚えておく (1 件目に答えた直後に開く 2 件目や、「あとで決める」で開き直したときにも鳴らさない)。
    pub(crate) fn mute_bell_for_restored_event(&mut self) {
        self.event_bell_muted.clear();
        if let Some(me) = self.player {
            let known = self.world.scripted().events.len();
            for p in self.world.pending_events() {
                if p.realm == me && usize::from(p.event) < known {
                    self.event_bell_muted.insert(p.id);
                }
            }
        }
    }

    /// いま答えるべき (後回しにしていない) プレイヤー宛ての出来事。
    pub(crate) fn next_player_event(&self) -> Option<gsg_core::PendingEvent> {
        self.player.and_then(|me| {
            // データの読み直しで消えた出来事は窓を描けないので数えない (暗幕だけ残って操作できなくなるのを防ぐ)。
            let known = self.world.scripted().events.len();
            self.world
                .pending_events()
                .iter()
                .find(|p| p.realm == me && !self.events_later.contains(&p.id) && usize::from(p.event) < known)
                .copied()
        })
    }

    /// 出来事の窓を出すか (ほかのモーダルとメニューが無いとき)。
    fn event_modal_shown(&self, has_event: bool) -> bool {
        has_event && !self.modal_active() && !self.menu_open
    }

    /// AI からの提案カード (講和・同盟) を出さない状態か。モーダル・出来事の窓・外交 / 履歴の窓・操作ガイドの間は出さない。
    fn proposal_card_blocked(&self, event_shown: bool) -> bool {
        self.modal_active() || event_shown || self.diplomacy_nav.is_open() || self.project_nav.is_open() || self.log_open || self.guide.page.is_some()
    }

    /// 講和の提案カードがいま出ているか (出ているときは同じ内容のトーストを重ねない)。
    pub(crate) fn peace_card_visible(&self) -> bool {
        self.player.is_some_and(|p| !self.world.peace_proposals_to(p).is_empty())
            && !self.proposal_card_blocked(self.event_modal_shown(self.next_player_event().is_some()))
    }

    /// 同盟の提案カードがいま出ているか。講和の提案が先に答えを待っているあいだは講和のカードを優先し、同盟のカードは出さない。
    pub(crate) fn alliance_card_visible(&self) -> bool {
        self.player
            .is_some_and(|p| self.world.peace_proposals_to(p).is_empty() && !self.world.alliance_proposals_to(p).is_empty())
            && !self.proposal_card_blocked(self.event_modal_shown(self.next_player_event().is_some()))
    }

    // ---- 初回操作ガイド (M5c) ----

    /// 操作ガイドの 1 枚目を開く (メニューは閉じる)。
    pub(crate) fn open_guide(&mut self) {
        self.menu_open = false;
        self.guide.page = Some(0);
    }

    /// 操作ガイドを閉じて既読にする (`[スキップ]`・`[×]`・`[始める]`・`Esc`)。
    pub(crate) fn close_guide(&mut self) {
        self.guide.page = None;
        if !self.guide.seen {
            self.guide.seen = true;
            crate::prefs::mark_guide_seen(&self.saves_dir);
        }
    }

    /// 操作ガイドが説明している対象に枠を重ねる。カード 1: 自軍の先頭の部隊 (画面外なら左上 [部隊])、
    /// カード 2: 左上 [物資] と自国の首都 ★、カード 3: 左上 [外交]。
    pub(crate) fn paint_guide_focus(
        &self,
        painter: &egui::Painter,
        view: &ui::hud::OverlayView<'_>,
        markers: &[ui::units::UnitMarker],
    ) {
        let Some(page) = self.guide.page else { return };
        let (Some(player), false) = (self.player, self.modal_active() || self.menu_open) else { return };
        let ctx = painter.ctx();
        let hud = |salt: &str| ui::hud::hud_cell_rect(ctx, salt);
        let mut hud_targets = Vec::new();
        match page {
            0 => {
                let first = self
                    .world
                    .units()
                    .iter()
                    .filter(|u| self.world.top_realm(u.owner) == player)
                    .map(|u| u.id)
                    .min();
                let counter = first.and_then(|id| markers.iter().find(|m| m.units.contains(&id)));
                match counter.map(ui::units::counter_rect).filter(|r| view.rect.contains_rect(*r)) {
                    Some(r) => ui::guide::paint_focus_frame(painter, r),
                    None => hud_targets.extend(hud("tl_units")),
                }
            }
            1 => {
                hud_targets.extend(hud("tl_supply"));
                let capital = self.world.temporary_capital(player).or_else(|| self.world.original_capital(player));
                if let Some(cap) = capital {
                    for m in ui::landmarks::build_landmark_markers(view, &self.world).iter().filter(|m| m.province == cap) {
                        let rects = ui::landmarks::marker_rects(m);
                        for (r, icon) in rects.into_iter().zip(&m.icons) {
                            if matches!(icon, ui::icons::Icon::Star | ui::icons::Icon::StarHollow) {
                                ui::guide::paint_focus_frame(painter, r);
                            }
                        }
                    }
                }
            }
            _ => hud_targets.extend(hud("tl_dip")),
        }
        if !hud_targets.is_empty() {
            ui::guide::paint_hud_focus(ctx, &hud_targets);
        }
    }

    // ---- セーブ / ロード ----

    pub(crate) fn quick_save(&mut self) {
        let path = saves::quicksave_path(&self.saves_dir);
        self.save_to(&path, &ui::loc::t("save.quick_saved", "クイックセーブしました"));
    }

    pub(crate) fn quick_load(&mut self) {
        let path = saves::quicksave_path(&self.saves_dir);
        self.load_file(&path);
    }

    pub(crate) fn save_new(&mut self) {
        let path = saves::new_save_path(&self.saves_dir, self.world.clock().tick);
        self.save_to(&path, &ui::loc::t("save.saved", "セーブしました"));
    }

    fn save_to(&mut self, path: &Path, ok_text: &str) {
        match saves::write_save(&self.world, path) {
            Ok(()) => {
                self.refresh_saves();
                #[cfg(target_arch = "wasm32")]
                if let Some(warn) = crate::web::take_storage_warning() {
                    self.console.push(LogKind::Error, warn.clone());
                    self.notify(warn, true);
                    return;
                }
                self.console.push(LogKind::Success, format!("セーブしました: {}", path.display()));
                self.notify(ok_text, false);
            }
            Err(e) => {
                self.console.push(LogKind::Error, format!("セーブに失敗しました: {e}"));
                self.notify(ui::loc::tf("save.failed", "セーブに失敗しました: {error}", &[("error", &e.to_string())]), true);
            }
        }
    }

    pub(crate) fn load_file(&mut self, path: &Path) {
        match saves::load_save(&mut self.world, path) {
            Ok(()) => {
                self.after_load();
                self.console.push(LogKind::Success, format!("ロードしました: {}", path.display()));
                self.notify(ui::loc::t("save.loaded", "ロードしました"), false);
            }
            Err(f) => {
                self.console.push(LogKind::Error, format!("ロードに失敗しました: {}", f.detail));
                self.notify(ui::loc::tf("save.load_failed", "ロードに失敗しました: {reason}", &[("reason", &f.player)]), true);
            }
        }
    }

    fn after_load(&mut self) {
        // セーブの続きは再生で検証できないので、記録だけ取り直す (`ReplayRecorder::resume`)。
        self.cut_replay("セーブを読み込んだ");
        self.validate_ids();
        self.diplomacy_pick = None;
        self.diplomacy_scene.invalidate();
        self.active_path = None;
        self.move_pick = false;
        self.confirm = None;
        self.menu_open = false;
        self.log_open = false;
        self.army_panel_open = false;
        self.diplomacy_nav.close();
        self.project_nav.close();
        self.decisions_open = false;
        self.inspect.reset();
        self.share_card = None;
        self.events_later.clear();
        self.phase = Phase::Playing;
        self.tick_driver.paused = true;
        self.player_units.clear();
        self.infer_player();
        self.mute_bell_for_restored_event();
        self.end_screen = if self.world.match_outcome().is_some() {
            if ui::outcome::total_conqueror(&self.world).is_some() {
                EndScreen::ConquestDismissed
            } else {
                EndScreen::Dismissed
            }
        } else if self.is_player_eliminated() {
            EndScreen::PlayerDefeatedDismissed
        } else {
            EndScreen::None
        };
    }

    pub(crate) fn refresh_saves(&mut self) {
        self.menu_saves = saves::list_saves(&self.saves_dir);
    }

    pub(crate) fn restart(&mut self) {
        let Some(dir) = self.assets_dir.clone() else {
            self.notify(ui::loc::t("restart.no_folder", "やり直せません (シナリオのフォルダが不明です)"), true);
            return;
        };
        match gsg_core::load_from_dir_with_warnings(&dir) {
            Ok((world, _warnings)) => {
                let previous = self.player;
                self.world = world;
                self.diplomacy_scene.invalidate();
                self.camera.set_wrap(self.world.wrap_x, self.world.wrap_y);
                self.selected = ProvinceId(0);
                self.hovered = ProvinceId(0);
                self.selection.clear();
                self.active_path = None;
                self.move_pick = false;
                self.confirm = None;
                self.menu_open = false;
                self.log_open = false;
                self.army_panel_open = false;
                self.diplomacy_nav.close();
                self.project_nav.close();
                self.decisions_open = false;
                self.inspect.reset();
                self.end_screen = EndScreen::None;
                self.share_card = None;
                self.guide.page = None;
                self.player = None;
                self.replay = None;
                self.replay_previous = None;
                self.events_later.clear();
                self.mute_bell_for_restored_event();
                self.player_units.clear();
                self.notices.clear();
                self.toast = None;
                self.toast_pending = None;
                self.tick_driver.paused = true;
                self.phase = Phase::NationSelect;
                self.nation_choice = previous.or_else(|| self.top_realms().first().copied());
                self.reload_loc_table(false);
                self.console.push(LogKind::Success, format!("シナリオを読み直しました: {}", dir.display()));
            }
            Err(e) => {
                self.console.push(LogKind::Error, format!("やり直しに失敗しました: {}", ui::error_chain(&e)));
                self.notify(ui::loc::t("restart.failed", "やり直しに失敗しました (現在の対局を続けます)"), true);
            }
        }
    }

    // ---- リプレイの記録 (M4b-2) ----

    /// シミュレーションのコマンドを適用する。記録中ならリプレイにも載せる (成功したものだけ)。
    pub(crate) fn apply_sim(&mut self, cmd: SimCommand) -> Result<gsg_core::CommandResult, CommandError> {
        match self.replay.as_mut() {
            Some(rec) => rec.apply(&mut self.world, cmd),
            None => self.world.apply_command(cmd),
        }
    }

    /// 対局の開始で記録を始める。tick 0 なら `reseed(scenario.seed)` は読み込み直後と同じ乱数の状態なので、
    /// 記録したログは `gsg-cli replay` で検証できる。途中からは reseed しない (`resume`)。
    pub(crate) fn start_replay(&mut self) {
        self.replay_previous = None;
        self.replay_data_hash = self.world.data_hash();
        self.replay = Some(if self.world.clock().tick == 0 {
            let seed = self.world.scenario().seed;
            gsg_core::ReplayRecorder::start(&mut self.world, seed)
        } else {
            gsg_core::ReplayRecorder::resume(&self.world, self.world.scenario().seed)
        });
    }

    /// 記録をここで区切る (それまでの記録は `replay_previous` に残す)。データの再読み込みで
    /// `data_hash` が変わったときと、セーブを読み込んだときに呼ぶ。
    pub(crate) fn cut_replay(&mut self, why: &str) {
        let Some(rec) = self.replay.take() else {
            return;
        };
        let log = rec.finish(&self.world);
        let count = log.commands.len();
        self.replay_previous = Some(log);
        self.replay_data_hash = self.world.data_hash();
        self.replay = Some(gsg_core::ReplayRecorder::resume(&self.world, self.world.scenario().seed));
        self.console.push(
            LogKind::Info,
            format!("{why}ため、リプレイの記録をここで区切りました (それまでのコマンド {count} 件は `replay` で保存できます)"),
        );
    }

    /// `replay` コマンド: 記録中のログ (と区切った前のログ) を saves フォルダへ書き出す。
    pub(crate) fn save_replay(&mut self) -> Result<String, String> {
        let Some(rec) = self.replay.clone() else {
            return Err("リプレイを記録していません (対局を始めると記録します)".to_string());
        };
        gsg_core::vfs::create_dir_all(&self.saves_dir).map_err(|e| e.to_string())?;
        let log = rec.finish(&self.world);
        let path = self.saves_dir.join("replay_current.json");
        gsg_core::vfs::write(&path, log.to_json_pretty()).map_err(|e| e.to_string())?;
        let mut text = format!("リプレイ ({} コマンド) を保存しました: {}", log.commands.len(), path.display());
        if let Some(prev) = &self.replay_previous {
            let prev_path = self.saves_dir.join("replay_previous.json");
            gsg_core::vfs::write(&prev_path, prev.to_json_pretty()).map_err(|e| e.to_string())?;
            text.push_str(&format!(" / 区切る前の記録: {}", prev_path.display()));
        }
        Ok(text)
    }

    // ---- 決定とイベント (M4b-2) ----

    pub(crate) fn execute_decision(&mut self, decision: String) {
        let Some(player) = self.player else {
            return;
        };
        match self.apply_sim(SimCommand::ExecuteDecision { realm: player, decision }) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message.clone());
                self.notify(result.message, false);
                self.report_tick_events(&result.events);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                self.notify(ui::loc::t("decision.failed", "実行できませんでした"), true);
            }
        }
    }

    pub(crate) fn choose_event_option(&mut self, pending: u32, option: u8) {
        let Some(player) = self.player else {
            return;
        };
        match self.apply_sim(SimCommand::ChooseEventOption { realm: player, pending, option }) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.report_tick_events(&result.events);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                self.notify(ui::loc::t("event.failed", "選択できませんでした"), true);
            }
        }
    }

    // ---- 編成・宣戦・ユニット命令 ----

    pub(crate) fn recruit_at(&mut self, owner: RealmId, province: ProvinceId, unit_type: Option<UnitTypeId>) {
        // 種類はコマンドに id 文字列で載せる (リプレイと同じ形)。
        let unit_type = unit_type.map(|t| self.world.catalog.unit_type(t).id.clone());
        match self.apply_sim(SimCommand::RecruitUnit { owner, province, unit_type }) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.report_tick_events(&result.events);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                // 内部 ID・英語の併記を含むコアの文言は出さず、プレイヤー向けの日本語にする (不足は必要量と現在量つき)。
                let text = match &e {
                    CommandError::InsufficientStockpile { .. }
                    | CommandError::InsufficientResource { .. }
                    | CommandError::BattleInProgress(_)
                    | CommandError::ProvinceNotOwned { .. } => ui::errors::command_error_text(&self.world, &e),
                    _ => ui::loc::t("recruit.failed", "編成できませんでした"),
                };
                self.notify(text, true);
            }
        }
    }

    pub(crate) fn declare_war_on(&mut self, target: RealmId) {
        let Some(player) = self.player else {
            return;
        };
        match self.apply_sim(SimCommand::DeclareWar { a: player, b: target }) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.report_tick_events(&result.events);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                let text = match &e {
                    CommandError::Truce { .. } | CommandError::Allied { .. } => ui::errors::command_error_text(&self.world, &e),
                    _ => ui::loc::t("war.failed", "宣戦布告できませんでした"),
                };
                self.notify(text, true);
            }
        }
    }

    /// M5b: 戦争中の `target` へ講和を提案する (1 タップ。相手が AI ならその場で答えが返り、通知に出る)。
    pub(crate) fn propose_peace(&mut self, target: RealmId, terms: PeaceTerms) {
        let Some(player) = self.player else {
            return;
        };
        match self.apply_sim(SimCommand::ProposePeace { from: player, to: target, terms }) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.report_tick_events(&result.events);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                let text = match e {
                    CommandError::PeaceProposalPending { .. } => ui::loc::t("error.peace_pending", "すでに講和を提案しています"),
                    CommandError::NotAtWar { .. } => ui::loc::t("error.not_at_war", "戦争中ではありません"),
                    _ => ui::loc::t("peace.propose_failed", "講和を提案できませんでした"),
                };
                self.notify(text, true);
            }
        }
    }

    /// M5b: 相手 (`from`) からの講和の提案に答える (提案カードの受諾 / 拒否)。
    pub(crate) fn respond_peace(&mut self, from: RealmId, accept: bool) {
        let Some(player) = self.player else {
            return;
        };
        match self.apply_sim(SimCommand::RespondPeace { from, to: player, accept }) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.report_tick_events(&result.events);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                self.notify(ui::loc::t("peace.respond_failed", "講和の提案に答えられませんでした（期限切れかもしれません）"), true);
            }
        }
    }

    /// M6: 外交のコマンド (同盟の提案・応答・破棄、包囲網の参加・離脱) を実行する。講和と同じ原則で、成功の結果は
    /// 履歴 (コンソール) と出来事の通知 (`report_diplomacy_events`) に任せ、ここでは別のトーストを重ねない。
    /// 失敗は内部 ID を出さない 1 行のトースト。
    fn run_diplomacy_command(&mut self, command: SimCommand) {
        match self.apply_sim(command) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.report_tick_events(&result.events);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                self.notify(ui::errors::command_error_text(&self.world, &e), true);
            }
        }
    }

    /// M6: `target` へ同盟を提案する (1 タップ。相手が AI ならその場で答えが返り、通知に出る)。
    pub(crate) fn propose_alliance(&mut self, target: RealmId) {
        if let Some(player) = self.player {
            self.run_diplomacy_command(SimCommand::ProposeAlliance { from: player, to: target });
        }
    }

    /// M6: 相手 (`from`) からの同盟の提案に答える (提案カード・外交パネルの受諾 / 拒否)。
    pub(crate) fn respond_alliance(&mut self, from: RealmId, accept: bool) {
        if let Some(player) = self.player {
            self.run_diplomacy_command(SimCommand::RespondAlliance { from, to: player, accept });
        }
    }

    /// M6: `target` との同盟を破棄する (確認ダイアログで承認されたあと)。
    pub(crate) fn break_alliance(&mut self, target: RealmId) {
        if let Some(player) = self.player {
            self.run_diplomacy_command(SimCommand::BreakAlliance { a: player, b: target });
        }
    }

    /// M6: `target` への包囲網に加わる。
    pub(crate) fn join_coalition(&mut self, target: RealmId) {
        if let Some(player) = self.player {
            self.run_diplomacy_command(SimCommand::JoinCoalition { realm: player, target });
        }
    }

    /// M6: `target` への包囲網から抜ける。
    pub(crate) fn leave_coalition(&mut self, target: RealmId) {
        if let Some(player) = self.player {
            self.run_diplomacy_command(SimCommand::LeaveCoalition { realm: player, target });
        }
    }

    pub(crate) fn stop_unit(&mut self, unit: UnitId) {
        if !self.can_command_unit(unit) {
            self.notify(ui::loc::t("order.foreign", "他国のユニットには命令できません"), true);
            return;
        }
        match self.apply_sim(SimCommand::StopUnit { unit }) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.notify(ui::loc::t("order.stopped", "移動を中止しました"), false);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                self.notify(ui::loc::t("order.stop_failed", "移動を中止できませんでした"), true);
            }
        }
    }

    pub(crate) fn stop_selected_units(&mut self) {
        let targets: Vec<UnitId> = self
            .selection
            .ids()
            .iter()
            .copied()
            .filter(|&u| self.can_command_unit(u) && self.world.unit(u).is_some_and(|x| x.movement.is_some()))
            .collect();
        if targets.is_empty() {
            self.notify(ui::loc::t("order.foreign", "他国のユニットには命令できません"), true);
            return;
        }
        let mut stopped = 0usize;
        for unit in targets {
            match self.apply_sim(SimCommand::StopUnit { unit }) {
                Ok(result) => {
                    self.console.push(LogKind::Success, result.message);
                    stopped += 1;
                }
                Err(e) => self.console.push(LogKind::Error, ui::error_chain(&e)),
            }
        }
        if stopped == 0 {
            self.notify(ui::loc::t("order.stop_failed", "移動を中止できませんでした"), true);
        } else if stopped == 1 {
            self.notify(ui::loc::t("order.stopped", "移動を中止しました"), false);
        } else {
            self.notify(ui::loc::tf("order.stopped_n", "{n} 部隊の移動を中止しました", &[("n", &stopped.to_string())]), false);
        }
    }

    // ---- イベントの通知 ----

    pub(crate) fn event_relevant(&self, e: &WorldEvent) -> bool {
        let realm = |r: RealmId| self.is_player_side(r);
        let province_involves_player = |p: ProvinceId| {
            let held_by_player =
                realm(self.world.province_owner(p)) || self.world.province(p).and_then(|q| q.controller).is_some_and(realm);
            let unit_of_player = self.world.units_at(p).any(|u| realm(u.owner));
            let attacking = self
                .world
                .battle_at(p)
                .is_some_and(|b| b.attackers.iter().filter_map(|&id| self.world.unit(id)).any(|u| realm(u.owner)));
            held_by_player || unit_of_player || attacking
        };
        let unit_relevant = |id: UnitId| {
            self.selection.contains(id)
                || self.player_units.contains(&id)
                || self.world.unit(id).is_some_and(|u| realm(u.owner))
        };
        match *e {
            WorldEvent::WarDeclared { a, b } => realm(a) || realm(b),
            WorldEvent::BattleStarted { province, .. } | WorldEvent::BattleEnded { province, .. } => {
                province_involves_player(province)
            }
            WorldEvent::UnitRecruited { owner, .. } => realm(owner),
            WorldEvent::MatchEnded { .. } => true,
            WorldEvent::UnitMoveBlocked { unit, .. }
            | WorldEvent::UnitDestroyed { unit, .. }
            | WorldEvent::UnitExpelled { unit, .. }
            | WorldEvent::UnitRetreated { unit, .. } => unit_relevant(unit),
            _ => false,
        }
    }

    pub(crate) fn snapshot_player_units(&mut self) {
        self.player_units = self
            .world
            .units()
            .iter()
            .filter(|u| self.is_player_side(u.owner))
            .map(|u| u.id)
            .collect();
    }

    /// M5b Step 3: 講和の提案・答え・終戦・割譲の通知。自陣営に関わるものはトースト。ほかの陣営どうしの本物の講和
    /// (終戦・割譲) もトーストにする (無音。効果音は `audio::triggers` が自陣営に関わるものだけ鳴らす)。ほかの陣営どうしの
    /// 降伏による終戦・領土の移動は履歴だけ (観戦中はすべてトースト)。割譲は 1 回の講和ごとに「割譲する側 → 受ける側」で
    /// 県の数をまとめて 1 行にする。
    /// 開発者モードのコンソールには内部 ID つきの 1 行を出す。
    fn report_peace_events(&mut self, events: &[WorldEvent]) {
        let player_involved = |app: &Self, a: RealmId, b: RealmId| app.is_player_side(a) || app.is_player_side(b);
        let province = ui::loc::label_province(&self.world);
        let mut ceded: std::collections::BTreeMap<(RealmId, RealmId), usize> = std::collections::BTreeMap::new();
        let peace_in_batch = events.iter().any(|e| matches!(e, WorldEvent::WarEnded { .. }));
        // 滅んだ陣営の県が占領者へ移るのは割譲ではないので「領土になりました」と書く。同じ処理に本物の講和の割譲が
        // あっても混ぜないよう、その陣営の RealmEliminated より後に出た所有の移動だけを降伏による移動として数える。
        let mut fallen: std::collections::BTreeSet<RealmId> = std::collections::BTreeSet::new();
        let mut capitulated: std::collections::BTreeMap<(RealmId, RealmId), usize> = std::collections::BTreeMap::new();
        // 同じ処理で新しく降伏した陣営。同一処理で「本物の割譲講和 → その後に降伏」が起きたとき、
        // 終盤の `is_realm_eliminated` を見て前の講和まで降伏と誤判定しないように先に集める。
        let newly_fallen: std::collections::BTreeSet<RealmId> = events
            .iter()
            .filter_map(|e| match *e {
                WorldEvent::RealmEliminated { realm } => Some(realm),
                _ => None,
            })
            .collect();
        // 同じ処理で宗主変更・併合された陣営 (自動の戦争終了は講和ではないので無関係プレイヤーには履歴のみ)。
        let reorganized: std::collections::BTreeSet<RealmId> = events
            .iter()
            .filter_map(|e| match *e {
                WorldEvent::RealmParentChanged { realm, .. } | WorldEvent::RealmAnnexed { target: realm, .. } => Some(realm),
                _ => None,
            })
            .collect();
        // 降伏した側か: コアは `RealmEliminated` → 所有の移動 → 解散 → `WarEnded` の順 (economy.rs の `capitulate`) なので、
        // 終戦の時点で `fallen` に入っている。2 回目以降の降伏では `RealmEliminated` が出ないので、陸地も部隊も無い (滅んだ)
        // 陣営かどうかも見る。
        let fell = |world: &gsg_core::World, fallen: &std::collections::BTreeSet<RealmId>, r: RealmId| {
            let top = world.top_realm(r);
            fallen.contains(&r)
                || fallen.contains(&top)
                || (!newly_fallen.contains(&top) && !reorganized.contains(&top) && world.is_realm_eliminated(top))
        };
        for e in events {
            match *e {
                WorldEvent::PeaceProposed { from, to, terms, expires_day } => {
                    let days = expires_day.saturating_sub(self.world.clock().day_index());
                    let dev = |app: &Self| {
                        let (f, t) = (ui::realm_display(&app.world, from, UiMode::Developer), ui::realm_display(&app.world, to, UiMode::Developer));
                        format!("{f}が{t}に{}を提案しました（日 {expires_day} まで）", ui::peace::terms_name(terms))
                    };
                    let line = dev(self);
                    self.console.push(LogKind::Info, line);
                    if self.is_player_side(to) {
                        let name = ui::realm_display(&self.world, from, self.ui_mode);
                        let text = ui::loc::tf("peace.notice.proposed", "{name}が{terms}を提案しました（あと {days} 日。{hint}）", &[("name", &name), ("terms", &ui::peace::terms_name(terms)), ("days", &days.to_string()), ("hint", &peace_card_hint())]);
                        // 提案カードが出る状態なら、同じ内容のトーストは重ねず履歴だけに残す。
                        let card_shown = self.peace_card_visible();
                        self.push_notice_with_kind(text, false, card_shown, ToastKind::PeaceCard);
                    }
                }
                WorldEvent::PeaceAnswered { from, to, terms, accepted, reason } => {
                    let reason_text = ui::peace::reason_text(reason);
                    let (df, dt) = (
                        ui::realm_display(&self.world, from, UiMode::Developer),
                        ui::realm_display(&self.world, to, UiMode::Developer),
                    );
                    let verdict = if accepted { "受諾" } else { "拒否" };
                    self.console.push(
                        LogKind::Info,
                        format!("{dt}が{df}の{}を{verdict}しました（{reason_text}）", ui::peace::terms_name(terms)),
                    );
                    let name = |app: &Self, r: RealmId| ui::realm_display(&app.world, r, app.ui_mode);
                    if self.is_player_side(from) {
                        // プレイヤーが出した提案への、相手 (AI) の答え。
                        let text = if accepted {
                            ui::loc::tf("peace.notice.accepted", "{name}が{terms}を受諾しました（{reason}）", &[("name", &name(self, to)), ("terms", &ui::peace::terms_name(terms)), ("reason", &reason_text)])
                        } else {
                            ui::loc::tf("peace.notice.refused", "{name}は講和を拒否しました（{reason}）", &[("name", &name(self, to)), ("reason", &reason_text)])
                        };
                        self.push_notice(text, !accepted, false);
                    } else if self.is_player_side(to) {
                        // プレイヤーへの提案の結果 (期限切れ・自分の答え)。受諾なら続く終戦の通知に任せる。
                        let text = match (accepted, reason) {
                            (_, gsg_core::PeaceReason::Expired) => {
                                Some(ui::loc::tf("peace.notice.expired", "{name}の講和の提案は期限切れになりました", &[("name", &name(self, from))]))
                            }
                            (false, _) => Some(ui::loc::tf("peace.notice.you_refused", "{name}の講和の提案を拒否しました", &[("name", &name(self, from))])),
                            (true, _) => None,
                        };
                        if let Some(text) = text {
                            self.push_notice(text, false, false);
                        }
                    }
                }
                WorldEvent::WarEnded { a, b } => {
                    let (da, db) = (
                        ui::realm_display(&self.world, a, UiMode::Developer),
                        ui::realm_display(&self.world, b, UiMode::Developer),
                    );
                    self.console.push(LogKind::Info, format!("{da}と{db}の戦争が終わりました"));
                    let truce = truce_note(ui::peace::truce_days_left(&self.world, a, b));
                    let text = ui::loc::tf("peace.notice.war_ended", "{a}と{b}の戦争が終わりました{truce}", &[("a", &ui::realm_display(&self.world, a, self.ui_mode)), ("b", &ui::realm_display(&self.world, b, self.ui_mode)), ("truce", &truce)]);
                    let mine = player_involved(self, a, b);
                    // 降伏や宗主変更・併合による自動終戦は履歴だけ。ほかの陣営どうしの本物の講和はトーストにする。
                    let auto_ended = fell(&self.world, &fallen, a)
                        || fell(&self.world, &fallen, b)
                        || reorganized.contains(&a)
                        || reorganized.contains(&b)
                        || reorganized.contains(&self.world.top_realm(a))
                        || reorganized.contains(&self.world.top_realm(b));
                    self.push_notice(text, false, auto_ended && !mine && self.player.is_some());
                }
                WorldEvent::RealmEliminated { realm } => {
                    fallen.insert(realm);
                }
                WorldEvent::ProvinceOwnerChanged { province: p, from: raw_from, to } => {
                    let (from, to) = (self.world.top_realm(raw_from), self.world.top_realm(to));
                    let by_fall = fell(&self.world, &fallen, raw_from) || fell(&self.world, &fallen, from);
                    *if by_fall { &mut capitulated } else { &mut ceded }.entry((from, to)).or_insert(0) += 1;
                    let place = ui::province_display(&self.world, p, UiMode::Developer);
                    let (df, dt) = (
                        ui::realm_display(&self.world, from, UiMode::Developer),
                        ui::realm_display(&self.world, to, UiMode::Developer),
                    );
                    self.console.push(LogKind::Info, format!("{place}の所有が{df}から{dt}へ移りました"));
                }
                _ => {}
            }
        }
        let transfers = ceded.into_iter().map(|(k, n)| (k, n, false)).chain(capitulated.into_iter().map(|(k, n)| (k, n, true)));
        for ((from, to), n, by_fall) in transfers {
            let (f, t) = (ui::realm_display(&self.world, from, self.ui_mode), ui::realm_display(&self.world, to, self.ui_mode));
            let text = if peace_in_batch && !by_fall {
                // 同じ処理の終戦の通知を上書きするので、停戦の日数はこちらに載せる。
                let truce = truce_note(ui::peace::truce_days_left(&self.world, from, to));
                ui::loc::tf("peace.notice.ceded", "{f}が{t}へ {n} {province}を割譲しました{truce}", &[("f", &f), ("t", &t), ("n", &n.to_string()), ("province", &province), ("truce", &truce)])
            } else {
                ui::loc::tf("peace.notice.capitulated", "{f}の {n} {province}が{t}の領土になりました", &[("f", &f), ("t", &t), ("n", &n.to_string()), ("province", &province)])
            };
            let mine = player_involved(self, from, to);
            // 失うのは自陣営に不利な知らせなので赤、得るのは通常。ほかの陣営どうしの講和の割譲はトースト、降伏は履歴だけ。
            let real_peace = peace_in_batch && !by_fall;
            let minor = !real_peace && !mine && self.player.is_some();
            self.push_notice(text, self.is_player_side(from), minor);
        }
    }

    /// M5a: 修正値の付与・解除 (首都陥落とその奪還など) の 1 行通知。自陣営と自陣営の交戦相手の分はトースト、
    /// ほかの陣営の分は履歴だけ (観戦中はすべてトースト)。赤 (エラー) にするのは自陣営に不利な知らせだけ。
    fn report_modifier_event(&mut self, e: &WorldEvent) {
        // 外れた修正値の効果は、もう World に無いのでイベントから取る。
        let (realm, effects, added) = match e {
            WorldEvent::ModifierAdded { realm, modifier, .. } => (*realm, breakdown::current_effects(&self.world, *realm, modifier), true),
            WorldEvent::ModifierRemoved { realm, lost, .. } => (*realm, lost.clone(), false),
            _ => return,
        };
        if let Some(text) = event_note(&self.world, e, UiMode::Developer) {
            self.console.push(LogKind::Info, text);
        }
        let Some(text) = event_note(&self.world, e, self.ui_mode) else {
            return;
        };
        let mine = self.is_player_side(realm);
        let notable = mine
            || self.player.is_some_and(|p| self.world.at_war(self.world.top_realm(p), self.world.top_realm(realm)));
        let harmful = breakdown::is_detrimental(&self.world, &effects);
        self.push_notice(text, mine && added == harmful, !notable && self.player.is_some());
    }

    /// M5a Step 4: 遷都・本来の首都の奪還の 1 行通知。対象の選び方は修正値の通知と同じ (自陣営と自陣営の交戦相手の
    /// 分はトースト、ほかの陣営の分は履歴だけ。観戦中はすべてトースト)。赤にするのは自陣営が遷都するとき
    /// (= 本来の首都を失っている) だけで、奪還や相手の遷都は赤くしない。
    fn report_capital_event(&mut self, e: &WorldEvent) {
        let WorldEvent::TemporaryCapitalChanged { realm, to, .. } = *e else {
            return;
        };
        if let Some(text) = event_note(&self.world, e, UiMode::Developer) {
            self.console.push(LogKind::Info, text);
        }
        let Some(text) = event_note(&self.world, e, self.ui_mode) else {
            return;
        };
        let mine = self.is_player_side(realm);
        let notable = mine
            || self.player.is_some_and(|p| self.world.at_war(self.world.top_realm(p), self.world.top_realm(realm)));
        self.push_notice(text, mine && to.is_some(), !notable && self.player.is_some());
    }

    /// M6 Step 3: 同盟・包囲網の通知 (9 種の出来事)。開発者モードのコンソールには全件、内部 ID つきの 1 行を出す。
    /// プレイヤー向けの通知 (トースト・履歴):
    /// - 自陣営への提案 (カードが出ていれば履歴だけ)・自陣営の提案への拒否 (赤)・提案の期限切れ / 取り下げ / 自分の拒否。
    /// - 同盟の成立 (ほかの陣営どうしも)・破棄 (自陣営の同盟国が相手なら赤)・包囲網の参加 / 離脱 (自陣営に関わらなければ履歴だけ。
    ///   標的が自陣営なら赤)・解散。
    /// - 自動参戦 (同盟の防衛・包囲網の一斉参戦) は 1 回の処理の分を 1 つの通知にまとめる (先頭のグループがあとの通知に
    ///   上書きされて消えないように)。自陣営に向かって参戦されるなら赤。観戦中はすべてトースト。
    fn report_diplomacy_events(&mut self, events: &[WorldEvent]) {
        let spectating_minor = |app: &Self, notable: bool| !notable && app.player.is_some();
        // 自動参戦のまとめ: (守られる側, 攻められた側) ごとの同盟の参戦者 / (標的, 防衛側か) ごとの包囲網の参戦者。
        let mut calls: std::collections::BTreeMap<(RealmId, RealmId), Vec<RealmId>> = std::collections::BTreeMap::new();
        let mut coal_calls: std::collections::BTreeMap<(RealmId, bool), (RealmId, Vec<RealmId>)> = std::collections::BTreeMap::new();
        let mut call_error = false;
        let mut call_player_involved = false;
        for e in events {
            if !matches!(
                e,
                WorldEvent::AllianceProposed { .. }
                    | WorldEvent::AllianceAnswered { .. }
                    | WorldEvent::AllianceFormed { .. }
                    | WorldEvent::AllianceBroken { .. }
                    | WorldEvent::AllianceCallToArms { .. }
                    | WorldEvent::CoalitionJoined { .. }
                    | WorldEvent::CoalitionLeft { .. }
                    | WorldEvent::CoalitionDissolved { .. }
                    | WorldEvent::CoalitionWarTriggered { .. }
            ) {
                continue;
            }
            if let Some(text) = event_note(&self.world, e, UiMode::Developer) {
                self.console.push(LogKind::Info, text);
            }
            let name = |app: &Self, r: RealmId| ui::realm_display(&app.world, r, app.ui_mode);
            match *e {
                WorldEvent::AllianceProposed { from, to, expires_day } => {
                    if self.is_player_side(to) {
                        let days = expires_day.saturating_sub(self.world.clock().day_index());
                        let text = ui::loc::tf(
                            "alliance.notice.proposed",
                            "{name}が同盟を提案しました（あと {days} 日。{hint}）",
                            &[("name", &name(self, from)), ("days", &days.to_string()), ("hint", &peace_card_hint())],
                        );
                        // 提案カードが出る状態なら、同じ内容のトーストは重ねず履歴だけに残す。
                        let card_shown = self.alliance_card_visible();
                        self.push_notice_with_kind(text, false, card_shown, ToastKind::AllianceCard);
                    }
                }
                WorldEvent::AllianceAnswered { from, to, accepted, reason } => {
                    let why = ui::diplomacy::reason_text(reason);
                    if self.is_player_side(from) && !accepted {
                        // 自分が出した提案を相手 (AI) に断られた。受諾なら直後の AllianceFormed に任せる。
                        let text = ui::loc::tf("alliance.notice.refused", "{name}は同盟を拒否しました（{reason}）", &[("name", &name(self, to)), ("reason", &why)]);
                        self.push_notice(text, true, false);
                    } else if self.is_player_side(to) {
                        let from_name = name(self, from);
                        let text = match reason {
                            gsg_core::AllianceReason::Expired => {
                                Some(ui::loc::tf("alliance.notice.expired", "{name}の同盟の提案は期限切れになりました", &[("name", &from_name)]))
                            }
                            gsg_core::AllianceReason::Invalidated => Some(ui::loc::tf(
                                "alliance.notice.invalidated",
                                "{name}の同盟の提案は、条件を満たさなくなったため取り下げられました",
                                &[("name", &from_name)],
                            )),
                            _ if !accepted => Some(ui::loc::tf("alliance.notice.you_refused", "{name}の同盟の提案を拒否しました", &[("name", &from_name)])),
                            _ => None,
                        };
                        if let Some(text) = text {
                            self.push_notice(text, false, false);
                        }
                    }
                }
                WorldEvent::AllianceFormed { .. } => {
                    if let Some(text) = event_note(&self.world, e, self.ui_mode) {
                        self.push_notice(text, false, false);
                    }
                }
                WorldEvent::AllianceBroken { a, b, by } => {
                    let other = if by == a { b } else { a };
                    let truce = truce_note(ui::peace::truce_days_left(&self.world, a, b));
                    if let Some(text) = event_note(&self.world, e, self.ui_mode) {
                        self.push_notice(format!("{text}{truce}"), self.is_player_side(other), false);
                    }
                }
                WorldEvent::CoalitionJoined { realm, target } | WorldEvent::CoalitionLeft { realm, target, .. } => {
                    let involved = self.is_player_side(realm)
                        || self.is_player_side(target)
                        || self.player.is_some_and(|p| self.world.in_coalition(p, target));
                    if let Some(text) = event_note(&self.world, e, self.ui_mode) {
                        let error = matches!(e, WorldEvent::CoalitionJoined { .. }) && self.is_player_side(target);
                        let minor = spectating_minor(self, involved);
                        self.push_notice(text, error, minor);
                    }
                }
                WorldEvent::CoalitionDissolved { .. } => {
                    if let Some(text) = event_note(&self.world, e, self.ui_mode) {
                        self.push_notice(text, false, false);
                    }
                }
                WorldEvent::AllianceCallToArms { ally, defender, attacker } => {
                    calls.entry((defender, attacker)).or_default().push(ally);
                    call_error |= self.is_player_side(attacker);
                    call_player_involved |= self.is_player_side(ally) || self.is_player_side(defender) || self.is_player_side(attacker);
                }
                WorldEvent::CoalitionWarTriggered { member, target, initiator, defensive } => {
                    coal_calls.entry((target, defensive)).or_insert((initiator, Vec::new())).1.push(member);
                    call_error |= self.is_player_side(target);
                    call_player_involved |= self.is_player_side(member) || self.is_player_side(target) || self.is_player_side(initiator);
                }
                _ => {}
            }
        }
        if calls.is_empty() && coal_calls.is_empty() {
            return;
        }
        let sep = ui::loc::t("diplomacy.list_sep", "・");
        let names = |app: &Self, rs: &[RealmId]| rs.iter().map(|&r| ui::realm_display(&app.world, r, app.ui_mode)).collect::<Vec<_>>().join(&sep);
        let mut parts: Vec<String> = Vec::new();
        for ((defender, attacker), allies) in &calls {
            parts.push(ui::loc::tf(
                "note.alliance.call_to_arms",
                "{ally}が同盟国の{defender}を守るため、{attacker}に参戦しました",
                &[
                    ("ally", &names(self, allies)),
                    ("defender", &ui::realm_display(&self.world, *defender, self.ui_mode)),
                    ("attacker", &ui::realm_display(&self.world, *attacker, self.ui_mode)),
                ],
            ));
        }
        for ((target, defensive), (initiator, members)) in &coal_calls {
            let key = if *defensive { "note.coalition.war_defensive" } else { "note.coalition.war_offensive" };
            let ja = if *defensive {
                "{initiator}が包囲網の加盟国に宣戦したため、{member}が包囲網として参戦しました"
            } else {
                "{initiator}が{target}に宣戦したため、包囲網の{member}が参戦しました"
            };
            parts.push(ui::loc::tf(
                key,
                ja,
                &[
                    ("member", &names(self, members)),
                    ("target", &ui::realm_display(&self.world, *target, self.ui_mode)),
                    ("initiator", &ui::realm_display(&self.world, *initiator, self.ui_mode)),
                ],
            ));
        }
        let minor = !call_player_involved && self.player.is_some();
        let notice_sep = ui::loc::t("diplomacy.notice_sep", " / ");
        self.push_notice(parts.join(&notice_sep), call_error, minor);
    }

    pub(crate) fn report_tick_events(&mut self, events: &[WorldEvent]) {
        // 効果音 (自陣営に関わる出来事だけ。World は読むだけ)。
        self.play_event_sounds(events);
        self.report_peace_events(events);
        for e in events {
            if let WorldEvent::ProvinceControllerChanged {
                province,
                old_controller,
                new_controller,
            } = *e
            {
                if self.player.is_some()
                    && self.is_player_side(old_controller)
                    && !self.is_player_side(new_controller)
                    && new_controller.0 != 0
                {
                    let dev_text = format!(
                        "{}が{}に占領されました",
                        ui::province_display(&self.world, province, UiMode::Developer),
                        ui::realm_display(&self.world, new_controller, UiMode::Developer),
                    );
                    self.console.push(LogKind::Error, dev_text);
                    let player_text = ui::loc::tf("notice.occupied", "{place}が{realm}に占領されました", &[("place", &ui::province_display(&self.world, province, self.ui_mode)), ("realm", &ui::realm_display(&self.world, new_controller, self.ui_mode))]);
                    self.push_notice(player_text, true, false);
                }
                continue;
            }
            if matches!(e, WorldEvent::ModifierAdded { .. } | WorldEvent::ModifierRemoved { .. }) {
                self.report_modifier_event(e);
            } else if matches!(
                e,
                WorldEvent::PlaceModifierAdded { .. }
                    | WorldEvent::PlaceModifierRemoved { .. }
                    | WorldEvent::BuildingChanged { .. }
            ) {
                // M7c-2: ステートと県の修正値 (M7d-2 の施設も) は一度に多数付きうるので、開発者モードのログだけに出す (県のパネルから見える)。
                if let Some(text) = event_note(&self.world, e, UiMode::Developer) {
                    self.console.push(LogKind::Info, text);
                }
                continue;
            }
            if matches!(e, WorldEvent::TemporaryCapitalChanged { .. }) {
                self.report_capital_event(e);
                continue;
            }
            let (kind, error, is_unit) = match *e {
                WorldEvent::UnitMoveBlocked { .. } => (LogKind::Error, true, true),
                WorldEvent::BattleStarted { .. } => (LogKind::Error, true, false),
                WorldEvent::BattleEnded { .. } => (LogKind::Success, false, false),
                WorldEvent::UnitDestroyed { .. } => (LogKind::Error, true, true),
                WorldEvent::UnitExpelled { .. } => (LogKind::Info, false, true),
                WorldEvent::UnitRetreated { .. } => (LogKind::Error, true, true),
                WorldEvent::UnitRecruited { .. } => (LogKind::Info, false, false),
                WorldEvent::MatchEnded { .. } => (LogKind::Success, false, false),
                WorldEvent::WarDeclared { .. } => (LogKind::Error, true, false),
                WorldEvent::AiCommandFailed { .. } => (LogKind::Error, false, false),
                WorldEvent::RealmEliminated { .. } => (LogKind::Error, true, false),
                // M4b-2: 自陣営の出来事・政策だけ通知する (他国の分は開発者モードのコンソールだけ)。
                WorldEvent::EventFired { realm, .. } | WorldEvent::DecisionTaken { realm, .. }
                | WorldEvent::EventOptionChosen { realm, .. } => {
                    if let Some(text) = event_note(&self.world, e, UiMode::Developer) {
                        self.console.push(LogKind::Info, text);
                    }
                    if self.is_player_side(realm) && !matches!(e, WorldEvent::DecisionTaken { .. }) {
                        if let Some(text) = event_note(&self.world, e, self.ui_mode) {
                            self.push_notice(text, false, false);
                        }
                    }
                    continue;
                }
                WorldEvent::ScriptEffectFailed { .. } => {
                    if let Some(text) = event_note(&self.world, e, UiMode::Developer) {
                        self.console.push(LogKind::Error, text);
                    }
                    continue;
                }
                // M7d-1: 自国の完了と、対象を失って消えたことだけを知らせる (ほかは開発者モードのログだけ)。
                WorldEvent::ProjectStarted { realm, .. }
                | WorldEvent::ProjectCompleted { realm, .. }
                | WorldEvent::ProjectCancelled { realm, .. } => {
                    if let Some(text) = event_note(&self.world, e, UiMode::Developer) {
                        self.console.push(LogKind::Info, text);
                    }
                    let lost = matches!(e, WorldEvent::ProjectCancelled { reason: ProjectCancelReason::TargetLost, .. });
                    if self.is_player_side(realm) && (lost || matches!(e, WorldEvent::ProjectCompleted { .. })) {
                        if let Some(text) = event_note(&self.world, e, self.ui_mode) {
                            self.push_notice(text, lost, false);
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            if let Some(text) = event_note(&self.world, e, UiMode::Developer) {
                self.console.push(kind, text);
            }
            // プレイヤー陣営の脱落は敗北画面と専用の通知 (check_match_end) で伝える。
            if let WorldEvent::RealmEliminated { realm } = *e {
                if self.is_player_side(realm) {
                    continue;
                }
            }
            let relevant = self.event_relevant(e);
            if is_unit && !relevant {
                continue;
            }
            if let Some(text) = event_note(&self.world, e, self.ui_mode) {
                let minor = !relevant && self.player.is_some();
                self.push_notice(text, error, minor);
            }
        }
        self.report_diplomacy_events(events);
        let should_auto_pause = self.auto_pause
            && self.phase == Phase::Playing
            && self.player.is_some()
            && !self.tick_driver.paused
            && events.iter().any(|e| match *e {
                WorldEvent::WarDeclared { a, b } => self.is_player_side(a) || self.is_player_side(b),
                WorldEvent::BattleStarted { .. } => self.event_relevant(e),
                WorldEvent::EventFired { realm, .. } => self.is_player_side(realm),
                // M5b: AI からの講和の提案は、考える時間のために一時停止する (カードで 1 タップで答える)。
                WorldEvent::PeaceProposed { to, .. } => self.is_player_side(to),
                // M6: 同盟の提案 (同じくカードで答える) と、同盟国 (AI) からの一方的な破棄。自分で破棄したときは止めない。
                WorldEvent::AllianceProposed { to, .. } => self.is_player_side(to),
                WorldEvent::AllianceBroken { a, b, by } => (self.is_player_side(a) || self.is_player_side(b)) && !self.is_player_side(by),
                WorldEvent::ProvinceControllerChanged {
                    old_controller,
                    new_controller,
                    ..
                } => self.is_player_side(old_controller) && !self.is_player_side(new_controller) && new_controller.0 != 0,
                _ => false,
            });
        if should_auto_pause {
            self.tick_driver.paused = true;
        }
    }

    // ---- 画面の部品から返ってきた操作 ----

    pub(crate) fn apply_hud_actions(&mut self, ctx: &egui::Context, actions: Vec<hud::HudAction>) {
        use hud::HudAction;
        for action in actions {
            // ボタン・パネルの短いティック (ホバーのプレビューは鳴らさない)。
            if !matches!(action, HudAction::Hover(_)) {
                self.ui_sfx(Sfx::Tap);
            }
            match action {
                HudAction::SetMapMode(mode) => self.set_map_mode(mode),
                HudAction::ToggleDiplomacyLegend => {
                    let open = self.diplomacy_legend_open(ctx);
                    self.diplomacy_legend = Some(!open);
                }
                HudAction::ResetDiplomacyCenter => self.reset_diplomacy_center(),
                HudAction::ToggleConsole => self.console.toggle(ctx),
                HudAction::Reload => self.run_line("reload"),
                HudAction::ResetCamera => self.camera.reset(),
                HudAction::TogglePause => {
                    if !self.modal_active() {
                        self.run_app_command(AppCommand::TogglePause, false);
                    }
                }
                HudAction::SetSpeed(speed) => self.run_app_command(AppCommand::SetSpeed(speed), false),
                HudAction::ToggleAdjacencyOverlay => self.show_adjacency_overlay = !self.show_adjacency_overlay,
                HudAction::ToggleDevMode => {
                    self.run_app_command(AppCommand::ToggleDevMode, false);
                    self.close_console_unless_developer(ctx);
                }
                HudAction::ToggleMenu => {
                    self.menu_open = !self.menu_open;
                    if self.menu_open {
                        // メニューと操作ガイドは重ねない (ガイドはメニューの「操作ガイド」から開き直せる)。
                        self.guide.page = None;
                        self.refresh_saves();
                        self.close_other_popups(ctx, Popup::Menu);
                    }
                }
                HudAction::ToggleArmyPanel => {
                    let has_army = self.army_panel_open || !self.selection.is_empty();
                    let compact = theme::is_compact(ctx.content_rect().size());
                    if self.diplomacy_nav.is_open() || self.project_nav.is_open() {
                        // 外交・仕事の窓に隠れている部隊パネルは、窓を閉じて前へ出す。
                        self.diplomacy_nav.close();
                        self.project_nav.close();
                        self.army_panel_open = true;
                        self.left_focus = LeftFocus::Army;
                    } else if compact && has_army && self.left_focus != LeftFocus::Army {
                        // 圧縮レイアウトで県パネルの裏に隠れている軍パネルは、閉じずに前へ出す。
                        self.army_panel_open = true;
                        self.left_focus = LeftFocus::Army;
                    } else if has_army {
                        self.army_panel_open = false;
                        self.selection.clear();
                        self.move_pick = false;
                    } else {
                        self.army_panel_open = true;
                        self.left_focus = LeftFocus::Army;
                    }
                }
                HudAction::ToggleDiplomacy => {
                    let hidden = theme::is_compact(ctx.content_rect().size()) && self.inspect.is_open();
                    if self.diplomacy_nav.is_open() && !hidden {
                        self.diplomacy_nav.close();
                    } else {
                        // 圧縮レイアウトで内訳カードの裏に隠れているときも、一覧を開き直す。
                        self.open_diplomacy(ctx, DipPage::List);
                    }
                }
                HudAction::OpenEnemies => self.open_enemies(ctx),
                HudAction::ToggleDecisions => {
                    self.decisions_open = !self.decisions_open;
                    if self.decisions_open {
                        self.close_other_popups(ctx, Popup::Decisions);
                    }
                }
                HudAction::ToggleProjects => {
                    let hidden = theme::is_compact(ctx.content_rect().size()) && self.inspect.is_open();
                    if self.project_nav.is_open() && !hidden {
                        self.project_nav.close();
                    } else {
                        self.project_nav.open(ProjectPage::List);
                        self.close_other_popups(ctx, Popup::Projects);
                    }
                }
                HudAction::ToggleLog => {
                    self.log_open = !self.log_open;
                    if self.log_open {
                        self.close_other_popups(ctx, Popup::Log);
                    }
                }
                HudAction::FocusBattle => {
                    // 選んだ県のパネルを見せるため、外交の窓を閉じる。
                    self.diplomacy_nav.close();
                    self.project_nav.close();
                    self.focus_active_battle();
                }
                HudAction::FocusCapital => {
                    self.diplomacy_nav.close();
                    self.project_nav.close();
                    self.focus_player_territory();
                }
                HudAction::Inspect(page) => self.toggle_inspect(ctx, page),
                HudAction::Hover(page) => self.hover_inspect(page),
            }
        }
    }

    fn focus_active_battle(&mut self) {
        let player_battle = |b: &gsg_core::Battle| {
            self.player.is_none_or(|p| {
                let held = self.world.same_top_realm(p, self.world.province_owner(b.province))
                    || self
                        .world
                        .province(b.province)
                        .and_then(|q| q.controller)
                        .is_some_and(|c| self.world.same_top_realm(p, c));
                let units = b
                    .attackers
                    .iter()
                    .chain(&b.defenders)
                    .any(|&id| self.world.unit(id).is_some_and(|u| self.world.same_top_realm(p, u.owner)));
                held || units
            })
        };
        let list: Vec<_> = self.world.battles().iter().filter(|b| player_battle(b)).collect();
        if list.is_empty() {
            return;
        }
        let next_idx = list
            .iter()
            .position(|b| b.province == self.selected)
            .map_or(0, |i| (i + 1) % list.len());
        let b = list[next_idx];
        self.selected = b.province;
        if let Some(uv) = crate::ui::anchors::anchor_uv(&self.world, b.province) {
            self.camera.center_on(uv);
        }
        if let Some(u) = b
            .attackers
            .iter()
            .chain(&b.defenders)
            .copied()
            .find(|&id| self.player.is_none_or(|p| self.world.unit(id).is_some_and(|u| self.world.same_top_realm(p, u.owner))))
        {
            self.selection.set_single(u);
        }
    }

    fn focus_player_territory(&mut self) {
        let Some(p) = self.player else {
            self.camera.reset();
            return;
        };
        let target = self
            .world
            .units()
            .iter()
            .find(|u| self.world.same_top_realm(p, u.owner))
            .map(|u| u.location)
            .or_else(|| {
                self.world
                    .provinces
                    .iter()
                    .find(|q| q.id.0 != 0 && q.kind == ProvinceKind::Land && q.controller.is_some_and(|c| self.world.same_top_realm(p, c)))
                    .map(|q| q.id)
            });
        if let Some(pid) = target {
            self.selected = pid;
            if let Some(uv) = crate::ui::anchors::anchor_uv(&self.world, pid) {
                self.camera.center_on(uv);
            }
        }
    }

    pub(crate) fn apply_inspector_actions(&mut self, actions: Vec<InspectorAction>) {
        for action in actions {
            // ほかのボタンは通常のティック (ホバーは鳴らさない)。部隊の選択 (少し高い音) は、命令できる部隊を選べたときだけ、
            // 選択を更新した後ろで鳴らす (相手の部隊を見るだけのときは鳴らさない)。
            match &action {
                InspectorAction::Hover(_)
                | InspectorAction::NarrowTo(_)
                | InspectorAction::SelectAllUnits(_)
                | InspectorAction::SelectHalf
                | InspectorAction::ToggleUnit(_)
                | InspectorAction::SelectProvinceUnits(_) => {}
                _ => self.ui_sfx(Sfx::Tap),
            }
            match action {
                InspectorAction::CloseProvince => {
                    self.selected = ProvinceId(0);
                }
                InspectorAction::CloseArmy => {
                    self.army_panel_open = false;
                    self.selection.clear();
                    self.move_pick = false;
                }
                InspectorAction::Recruit { owner, province, unit_type } => self.recruit_at(owner, province, unit_type),
                InspectorAction::DeclareWar(target) => self.confirm = Some(Confirm::DeclareWar(target)),
                // 県パネルから開くときは、そのページだけの新しい履歴。ほかの枠は `show_overlays` が閉じる。
                InspectorAction::OpenNation(r) => self.diplomacy_nav.open(DipPage::Realm(self.world.top_realm(r))),
                InspectorAction::OpenProjects(place) => {
                    let page = ProjectPage::Place(place);
                    match place {
                        // 国家ビューから開くときは、戻ると国家ビュー。
                        ui::projects::Place::Realm(_) => self.project_nav.open_from_nation(page, self.diplomacy_nav.clone()),
                        ui::projects::Place::Province(_) => self.project_nav.open(page),
                    }
                }
                InspectorAction::ProposePeace { target, terms } => self.propose_peace(target, terms),
                InspectorAction::RespondPeace { from, accept } => self.respond_peace(from, accept),
                InspectorAction::ProposeAlliance(target) => self.propose_alliance(target),
                InspectorAction::RespondAlliance { from, accept } => self.respond_alliance(from, accept),
                InspectorAction::BreakAlliance(target) => self.confirm = Some(Confirm::BreakAlliance(target)),
                InspectorAction::JoinCoalition(target) => self.join_coalition(target),
                InspectorAction::LeaveCoalition(target) => self.leave_coalition(target),
                InspectorAction::PickMoveTarget => {
                    self.move_pick = self.selection.ids().iter().any(|&u| self.can_command_unit(u));
                }
                InspectorAction::CancelMovePick => self.move_pick = false,
                InspectorAction::StopUnit(unit) => self.stop_unit(unit),
                InspectorAction::StopSelected => self.stop_selected_units(),
                InspectorAction::NarrowTo(unit) => {
                    if self.can_command_unit(unit) {
                        self.ui_sfx(Sfx::Select);
                    }
                    self.selection.set_single(unit);
                    self.move_pick = false;
                }
                InspectorAction::SelectAllUnits(ids) => {
                    if ids.iter().any(|&u| self.can_command_unit(u)) {
                        self.ui_sfx(Sfx::Select);
                    }
                    self.selection.set_many(ids);
                    self.move_pick = false;
                }
                InspectorAction::SelectHalf => {
                    let halved = self.selection.select_half();
                    if halved && self.selection.ids().iter().any(|&u| self.can_command_unit(u)) {
                        self.ui_sfx(Sfx::Select);
                    }
                    self.move_pick = false;
                }
                InspectorAction::ToggleUnit(unit) => {
                    if self.can_command_unit(unit) {
                        self.ui_sfx(Sfx::Select);
                    }
                    self.selection.toggle(unit);
                    self.move_pick = false;
                }
                InspectorAction::SelectProvinceUnits(prov) => {
                    let own: Vec<UnitId> = self
                        .world
                        .units_at(prov)
                        .filter(|u| self.can_command_unit(u.id))
                        .map(|u| u.id)
                        .collect();
                    // 選ぶ音は、命令できる (自陣営の) 部隊が 1 つでもあったときだけ。
                    if !own.is_empty() {
                        self.ui_sfx(Sfx::Select);
                    }
                    let list = if own.is_empty() {
                        self.world.units_at(prov).map(|u| u.id).collect()
                    } else {
                        own
                    };
                    if !list.is_empty() {
                        self.selection.set_many(list);
                    }
                }
                InspectorAction::Inspect(page) => self.inspect.toggle(page),
                InspectorAction::Hover(page) => self.hover_inspect(page),
            }
        }
    }

    /// インスペクトカードを固定する (いま開いているものと同じ入口なら閉じる)。圧縮レイアウトでは他のポップアップを閉じる。
    fn toggle_inspect(&mut self, ctx: &egui::Context, page: InspectPage) {
        self.inspect.toggle(page);
        if self.inspect.is_open() {
            self.close_other_popups(ctx, Popup::Breakdown);
        }
    }

    /// 入口へのホバー (PC だけ。タッチ操作中は残るホバーでカードを出さない)。
    fn hover_inspect(&mut self, page: InspectPage) {
        if self.guide.input != ui::guide::InputKind::Touch {
            self.inspect.hover(page);
        }
    }

    pub(crate) fn web_scenario(&self) -> Option<WebScenario> {
        #[cfg(target_arch = "wasm32")]
        {
            Some(crate::ui::outcome::bundled_scenario(self.assets_dir.as_deref()).unwrap_or(WebScenario::Simple))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            None
        }
    }

    /// シナリオの切替欄に出すもの (Web 版だけ)。
    fn web_scenarios(&self) -> Option<screens::WebScenarios<'_>> {
        Some(screens::WebScenarios { current: self.web_scenario()?, titles: self.web_titles.as_ref()? })
    }

    /// 切替欄に出す同梱シナリオの名前を、いまの表示言語で読み直す (切替欄の無い Native では何もしない)。
    pub(crate) fn reload_web_titles(&mut self) {
        if self.web_scenario().is_none() {
            return;
        }
        let mut log = Vec::new();
        self.web_titles = Some(ui::scenario_title::load_web_titles(Path::new(""), self.lang, &mut log));
        for line in log {
            self.console.push(LogKind::Error, format!("シナリオの表示名を読めません: {line}"));
        }
    }

    pub(crate) fn switch_web_scenario(&mut self, target: WebScenario) {
        #[cfg(target_arch = "wasm32")]
        {
            crate::web::switch_scenario(target, self.lang_override.is_some());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = target;
        }
    }

    fn web_fullscreen(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            crate::web::is_fullscreen()
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            false
        }
    }

    fn toggle_web_fullscreen(&self, ctx: &egui::Context) {
        #[cfg(target_arch = "wasm32")]
        {
            crate::web::toggle_fullscreen(ctx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = ctx;
        }
    }

    /// 表示言語の選び方を変える (メニュー「言語」)。起動時の指定 (`--lang` / `#en` `#ja`) より手で選んだ方を優先し、
    /// 選び方を `prefs` に残して、シナリオの文言の表を読み直す。`World` / `state_hash` には触れない。
    pub(crate) fn set_lang_pref(&mut self, pref: ui::loc::LangPref) {
        self.lang_pref = pref;
        self.lang_override = None;
        crate::prefs::save_lang_pref(&self.saves_dir, pref);
        self.lang = ui::loc::resolve_lang(None, pref, ui::loc::detect_system_lang());
        self.reload_loc_table(false);
        #[cfg(target_arch = "wasm32")]
        crate::web::set_document_lang(self.lang.code(), true);
    }

    /// `assets_dir` のシナリオの文言の表 (`loc/<lang>.json`) を、いまの表示言語で読み直して有効にする。
    pub(crate) fn reload_loc_table(&mut self, announce: bool) {
        self.loc_table = crate::load_loc_table(self.assets_dir.as_deref(), self.lang, &mut self.console, announce);
        ui::loc::set_active(self.lang, &self.loc_table);
        self.reload_web_titles();
    }

    /// 効果音の設定を変えて `prefs` に残す。
    fn set_audio_settings(&mut self, settings: AudioSettings) {
        self.audio.settings = settings;
        crate::prefs::save_audio_settings(&self.saves_dir, settings);
    }

    pub(crate) fn apply_menu_actions(&mut self, actions: Vec<MenuAction>) {
        for action in actions {
            // メニューの操作は短いティック (効果音の設定は、変えたあとの設定で 1 度だけ鳴らして確かめられる)。
            match action {
                MenuAction::ToggleSfx => {
                    let s = self.audio.settings;
                    self.set_audio_settings(AudioSettings { enabled: !s.enabled, ..s });
                }
                MenuAction::SetSfxVolume(v) => {
                    let s = self.audio.settings;
                    self.set_audio_settings(AudioSettings { volume: audio::snap_volume(v), ..s });
                }
                _ => {}
            }
            self.ui_sfx(Sfx::Tap);
            match action {
                MenuAction::QuickSave => self.quick_save(),
                MenuAction::QuickLoad => self.quick_load(),
                MenuAction::SaveNew => self.save_new(),
                MenuAction::LoadFile(path) => self.load_file(&path),
                MenuAction::Restart => self.confirm = Some(Confirm::Restart),
                MenuAction::Quit => self.confirm = Some(Confirm::Quit),
                MenuAction::SetUiScale(scale) => self.ui_scale = scale,
                MenuAction::SetLang(pref) => self.set_lang_pref(pref),
                MenuAction::ToggleAutoPause => {
                    self.auto_pause = !self.auto_pause;
                    let state = if self.auto_pause {
                        ui::loc::t("menu.on", "オン")
                    } else {
                        ui::loc::t("menu.off", "オフ")
                    };
                    let text = ui::loc::tf(
                        "menu.auto_pause.toggled",
                        "重要イベントで自動一時停止を{state}にしました",
                        &[("state", &state)],
                    );
                    self.notify(text, false);
                }
                MenuAction::ToggleDevMode => {
                    self.run_app_command(AppCommand::ToggleDevMode, false);
                }
                MenuAction::Close => self.menu_open = false,
                MenuAction::OpenGuide => {
                    self.menu_open = false;
                    self.open_guide();
                }
                MenuAction::Spectate => self.begin_match(None),
                MenuAction::PlayAs(realm) => self.begin_match(Some(realm)),
                MenuAction::SwitchScenario(target) => self.switch_web_scenario(target),
                // 効果音の設定は上で反映済み。
                MenuAction::ToggleSfx | MenuAction::SetSfxVolume(_) => {}
                // 全画面切替は Egui コンテキストが必要なため呼び出し側の show_overlays で処理する。
                MenuAction::ToggleFullscreen => {}
            }
        }
    }

    /// 外交マップの凡例を開いているか。操作するまでは、広い画面で開き、圧縮レイアウトで閉じておく。
    pub(crate) fn diplomacy_legend_open(&self, ctx: &egui::Context) -> bool {
        self.diplomacy_legend.unwrap_or_else(|| !theme::is_compact(ctx.content_rect().size()))
    }

    /// 外交マップの内容を今の関係に合わせる (変わっていなければ何もしない)。
    pub(crate) fn refresh_diplomacy_scene(&mut self) {
        // 国のページが出ている間は、色分けの中心をその国にする (窓を閉じても中心は残る)。
        let page = self.diplomacy_nav.realm().filter(|_| self.phase == Phase::Playing);
        if let Some(r) = page {
            self.diplomacy_pick = Some(r);
        }
        self.diplomacy_scene.set_keep_landless(page.is_some());
        let (pick, home) = match self.phase {
            Phase::NationSelect => (None, self.nation_choice),
            Phase::Playing => (self.diplomacy_pick, self.player),
        };
        self.diplomacy_scene.refresh(&self.world, pick, home);
    }

    /// 外交の窓をそのページだけの新しい履歴で開き、ほかの枠を閉じる。
    pub(crate) fn open_diplomacy(&mut self, ctx: &egui::Context, page: DipPage) {
        self.diplomacy_nav.open(page);
        self.close_other_popups(ctx, Popup::Diplomacy);
    }

    /// 上端の「交戦」: 相手が 1 国ならその国、2 国以上なら一覧。開いていても閉じずに切り替える。
    fn open_enemies(&mut self, ctx: &egui::Context) {
        let Some(p) = self.player else {
            return;
        };
        let enemies: Vec<RealmId> = self.top_realms().into_iter().filter(|&r| r != p && self.world.at_war(p, r)).collect();
        let page = match enemies[..] {
            [only] => DipPage::Realm(only),
            _ => DipPage::List,
        };
        self.open_diplomacy(ctx, page);
    }

    /// 凡例の「自国」: 中心を自国に戻し、国家ビューが開いていれば自国のページにする (観戦中は閉じる)。
    fn reset_diplomacy_center(&mut self) {
        self.diplomacy_pick = None;
        if self.diplomacy_nav.realm().is_some() {
            match self.player {
                Some(p) => self.diplomacy_nav.go(DipPage::Realm(self.world.top_realm(p))),
                None => self.diplomacy_nav.close(),
            }
        }
    }

    /// 外交の窓の中の移動。
    fn apply_nav_action(&mut self, nav: NavAction) {
        self.ui_sfx(Sfx::Tap);
        match nav {
            NavAction::Close => self.diplomacy_nav.close(),
            NavAction::Back => self.diplomacy_nav.back(),
            NavAction::Go(page) => self.diplomacy_nav.go(page),
            NavAction::ShowOnMap(r) => {
                self.set_map_mode(MapView::Diplomacy);
                self.diplomacy_pick = Some(r);
            }
        }
    }

    /// 仕事の窓の中の操作。
    fn apply_project_action(&mut self, action: ProjectAction) {
        self.ui_sfx(Sfx::Tap);
        match action {
            ProjectAction::Close => self.project_nav.close(),
            ProjectAction::Back => {
                if let Some(origin) = self.project_nav.back() {
                    self.diplomacy_nav = origin;
                }
            }
            ProjectAction::Tab(i) => self.project_nav.tab = i,
            ProjectAction::Open(page) => self.project_nav.push(page),
            ProjectAction::Inspect(page) => self.inspect.toggle(page),
            ProjectAction::Start { project, target } => self.start_project(project, target),
            ProjectAction::Cancel { project, target } => self.confirm = Some(Confirm::CancelProject { project, target }),
        }
    }

    pub(crate) fn start_project(&mut self, project: usize, target: ProjectTarget) {
        let (Some(player), Some(id)) = (self.player, self.world.projects().get(project).map(|p| p.id.clone())) else {
            return;
        };
        self.run_project_command(SimCommand::StartProject { realm: player, project: id, target });
    }

    pub(crate) fn cancel_project(&mut self, project: usize, target: ProjectTarget) {
        let (Some(player), Some(id)) = (self.player, self.world.projects().get(project).map(|p| p.id.clone())) else {
            return;
        };
        self.run_project_command(SimCommand::CancelProject { realm: player, project: id, target });
    }

    /// 開始と中止。結果は一覧にそのまま出るので、通知は失敗だけ (完了と対象を失ったことは日次の出来事で知らせる)。
    /// 済んだら 1 つ前の画面へ戻る。
    fn run_project_command(&mut self, command: SimCommand) {
        match self.apply_sim(command) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.report_tick_events(&result.events);
                if matches!(self.project_nav.page(), Some(ProjectPage::Detail { .. })) {
                    if let Some(origin) = self.project_nav.back() {
                        self.diplomacy_nav = origin;
                    }
                }
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                self.notify(ui::errors::command_error_text(&self.world, &e), true);
            }
        }
    }

    /// 上部「部隊」ボタンの押下表示。圧縮レイアウトで軍パネルが県パネルの裏に隠れている間は押下にしない。
    pub(crate) fn army_button_active(&self, compact: bool) -> bool {
        let has_army = self.army_panel_open || !self.selection.is_empty();
        has_army && !(compact && self.left_focus != LeftFocus::Army && self.selected.0 != 0)
    }

    /// メニュー・外交・決定・履歴は 1 つだけ開く (今開いた `keep` 以外を閉じる)。インスペクトカードは圧縮レイアウトでだけ
    /// 他のポップアップと排他にし (狭い画面で重ねない)、広い画面では並べて出す (カードが左の枠の右へ寄る)。
    fn close_other_popups(&mut self, ctx: &egui::Context, keep: Popup) {
        let compact = theme::is_compact(ctx.content_rect().size());
        if keep != Popup::Breakdown || compact {
            self.menu_open &= keep == Popup::Menu;
            if keep != Popup::Diplomacy {
                self.diplomacy_nav.close();
            }
            if keep != Popup::Projects {
                self.project_nav.close();
            }
            self.decisions_open &= keep == Popup::Decisions;
            self.log_open &= keep == Popup::Log;
        }
        if keep != Popup::Breakdown && compact {
            self.inspect.close();
        }
    }

    /// 圧縮レイアウト中の左パネルの優先側を、直近にタップ (選択) した方へ更新する。
    fn track_left_focus(&mut self) {
        let units: Vec<UnitId> = self.selection.ids().to_vec();
        if self.selected != self.left_seen.0 {
            if self.selected.0 != 0 {
                self.left_focus = LeftFocus::Province;
            }
        } else if units != self.left_seen.1 && !units.is_empty() {
            self.left_focus = LeftFocus::Army;
        }
        self.left_seen = (self.selected, units);
    }

    /// 一時通知トースト (新しい通知があれば開始 / 期限切れで消す / 表示中は再描画を予約)。
    fn show_toast(&mut self, ctx: &egui::Context, compact: bool) {
        let now = ctx.input(|i| i.time);
        if let Some((text, error, kind)) = self.toast_pending.take() {
            let secs = if error { theme::TOAST_ERROR_SECS } else { theme::TOAST_SECS };
            self.toast = Some(ToastState { text, error, expires: now + secs, kind });
        }
        let Some(t) = self.toast.clone() else {
            return;
        };
        // 提案のトーストは、あとから同じ提案のカードが出たら重ねない (外交の窓を閉じたときなど)。
        // 種類 (講和 / 同盟) で厳密に見るので、講和のカードが出ているあいだに同盟のトーストを誤って消すことはない。
        match t.kind {
            ToastKind::PeaceCard if self.peace_card_visible() => {
                self.toast = None;
                return;
            }
            ToastKind::AllianceCard if self.alliance_card_visible() => {
                self.toast = None;
                return;
            }
            _ => {}
        }
        if now >= t.expires {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after_secs((t.expires - now).max(0.0) as f32 + 0.05);
        match hud::toast(ctx, &ToastView { text: &t.text, error: t.error }, compact) {
            ToastAction::None => {}
            ToastAction::Dismiss => self.toast = None,
            ToastAction::OpenLog => {
                self.toast = None;
                self.inspect.close();
                self.close_other_popups(ctx, Popup::Log);
                self.log_open = true;
            }
        }
    }

    /// 5 クラスタ HUD とモーダル画面を描画し、入力された操作を反映する。
    pub(crate) fn show_overlays(&mut self, ctx: &egui::Context) {
        ui::gfx::sync_root(ctx, self.assets_dir.as_deref(), self.gfx_generation);
        // 入口のホバーは毎フレーム、描くときに書き直す (カードのプレビュー用)。
        self.inspect.begin_frame();
        let screen = ctx.content_rect().size();
        let compact = theme::is_compact(screen);
        let mut top_state = self.top_bar_state();
        top_state.compact = compact;
        top_state.army_visible = self.army_button_active(compact);
        let strip = hud::map_mode_strip(
            ctx,
            &MapStripState { map_mode: self.map_mode, labels: self.localized_labels() },
        );
        self.apply_hud_actions(ctx, strip);
        if self.map_mode == MapView::Diplomacy {
            self.refresh_diplomacy_scene();
            let labels = self.localized_labels();
            let actions = ui::diplomacy_map::legend(
                ctx,
                &ui::diplomacy_map::LegendState {
                    world: &self.world,
                    scene: &self.diplomacy_scene,
                    player: self.player,
                    mode: self.ui_mode,
                    open: self.diplomacy_legend_open(ctx),
                    bottom: theme::MM_STRIP_H - theme::PANEL_BORDER_WIDTH,
                    width: hud::map_strip_outer_width(ctx, &labels),
                },
            );
            self.apply_hud_actions(ctx, actions);
        }

        let dev_actions = hud::dev_strip(ctx, &top_state);
        self.apply_hud_actions(ctx, dev_actions);

        if self.phase == Phase::NationSelect {
            let title = ui::scenario_title::ScenarioTitle::current(&self.world, self.assets_dir.as_deref());
            let actions = screens::nation_select(
                ctx,
                &self.world,
                self.nation_choice,
                self.ui_mode,
                self.web_scenarios(),
                self.web_fullscreen(),
                &screens::LauncherInfo { title: &title, lang: self.lang },
            );
            for a in actions {
                self.ui_sfx(Sfx::Tap);
                match a {
                    NationAction::Choose(r) => self.nation_choice = Some(r),
                    NationAction::Start(r) => {
                        #[cfg(target_arch = "wasm32")]
                        crate::web::try_auto_fullscreen_landscape();
                        self.begin_match(Some(r));
                    }
                    NationAction::Spectate => self.begin_match(None),
                    NationAction::SwitchScenario(target) => self.switch_web_scenario(target),
                    NationAction::ToggleFullscreen => self.toggle_web_fullscreen(ctx),
                    NationAction::SetLang(pref) => self.set_lang_pref(pref),
                }
            }
            return;
        }

        let mut hud_actions = hud::top_left_cluster(ctx, &top_state);
        hud_actions.extend(hud::top_right_cluster(ctx, &top_state));
        self.apply_hud_actions(ctx, hud_actions);

        // 出来事の窓が出ているあいだは左のポップアップ (外交・決定・履歴) を隠す (フラグは残るので、窓を閉じればまた出る)。
        let next_event = self.next_player_event();
        let event_shown = self.event_modal_shown(next_event.is_some());
        let now = ctx.input(|i| i.time);
        match next_event.filter(|_| event_shown) {
            Some(p) => {
                if self.event_modal_since.is_none_or(|(id, _)| id != p.id) {
                    self.event_modal_since = Some((p.id, now));
                    // 出来事の窓が開いた (自陣営宛ての出来事だけがここへ来る)。ロード等の前から待っていた出来事では鳴らさない。
                    // 「あとで決める」で開き直したときも鳴らさないよう、ここでは集合から外さない (回答・期限切れで掃除する)。
                    if !self.event_bell_muted.contains(&p.id) {
                        self.audio.play(Sfx::Bell);
                    }
                }
            }
            None => self.event_modal_since = None,
        }
        // 出た直後の 0.3 秒は Space を無視する: 一時停止の切替やボタンの決定が、窓の出た瞬間の連打で誤って働かないように。
        if let Some((_, since)) = self.event_modal_since {
            if now - since < theme::EVENT_SPACE_GUARD_SECS {
                ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
                ctx.request_repaint_after_secs(theme::EVENT_SPACE_GUARD_SECS as f32);
            }
        }

        let history: Vec<Notice> = {
            let skip = self.notices.len().saturating_sub(hud::LOG_HISTORY_ROWS);
            self.notices.iter().skip(skip).cloned().collect()
        };
        let history_refs: Vec<&Notice> = history.iter().collect();
        if hud::log_popup(ctx, &history_refs, self.log_open && !event_shown, compact) {
            self.log_open = false;
        }

        // 国家ビューの対象は常に最上位の陣営。圧縮レイアウトで内訳カードが出ている間は、窓を隠すだけにする。
        self.diplomacy_nav.normalize(&self.world);
        let page = self.diplomacy_nav.page().filter(|_| !event_shown && !(compact && self.inspect.is_open()));
        if let Some(page) = page {
            let (nav, dip_actions) = ui::nation_view::window(
                ctx,
                &ui::nation_view::WindowCtx {
                    world: &self.world,
                    player: self.player,
                    mode: self.ui_mode,
                    compact,
                    page,
                    on_diplomacy_map: self.map_mode == MapView::Diplomacy,
                    can_back: self.diplomacy_nav.can_back(),
                },
            );
            if let Some(nav) = nav {
                self.apply_nav_action(nav);
            }
            let opened_projects = dip_actions.iter().any(|a| matches!(a, InspectorAction::OpenProjects(_)));
            self.apply_inspector_actions(dip_actions);
            if opened_projects {
                self.close_other_popups(ctx, Popup::Projects);
            }
        }

        // M7d-1: 日数のかかる仕事の窓。出来事の窓の間は隠し、圧縮レイアウトでは内訳カードの裏に出さない。
        self.project_nav.normalize(&self.world);
        if let (Some(player), true) = (self.player, self.project_nav.is_open() && !event_shown && !(compact && self.inspect.is_open())) {
            let action = ui::projects::window(
                ctx,
                &ui::projects::WindowCtx { world: &self.world, player, mode: self.ui_mode, compact, nav: &self.project_nav },
            );
            if let Some(action) = action {
                self.apply_project_action(action);
            }
        }

        // M4b-2: 政策ポップアップと出来事の窓。
        for a in screens::decisions_popup(ctx, &self.world, self.player, self.decisions_open && !event_shown, compact) {
            self.ui_sfx(Sfx::Tap);
            match a {
                DecisionAction::Close => self.decisions_open = false,
                DecisionAction::Execute(id) => self.execute_decision(id),
                DecisionAction::OpenEvent(id) => {
                    self.events_later.remove(&id);
                }
            }
        }
        // 後回しにしたものは窓を出さない (期限が過ぎて消えたものは忘れる)。
        let live: std::collections::BTreeSet<u32> = self.world.pending_events().iter().map(|p| p.id).collect();
        self.events_later.retain(|id| live.contains(id));
        self.event_bell_muted.retain(|id| live.contains(id));
        // M5b: AI からの講和の提案カード (非モーダル)。モーダル・出来事の窓・外交/履歴の窓の間は出さない
        // (compact では重なる。提案は状態から作るので、窓を閉じればまた出る)。
        if let (Some(player), false) = (self.player, self.proposal_card_blocked(event_shown)) {
            // 講和の提案が先に答えを待っているあいだは講和のカードだけ。答えたあとで同盟のカードが出る。
            let actions = if !self.world.peace_proposals_to(player).is_empty() {
                ui::peace::proposal_card(ctx, &self.world, player, self.ui_mode)
            } else if !self.world.alliance_proposals_to(player).is_empty() {
                ui::diplomacy::proposal_card(ctx, &self.world, player, self.ui_mode)
            } else {
                Vec::new()
            };
            self.apply_inspector_actions(actions);
        }
        // ブロッキングなモーダル (出来事・終局・共有・確認) を描いた順に集める。背面にスクリムを敷いて並べ直すのに使う。
        let mut modals: Vec<egui::Id> = Vec::new();
        // 暗幕は最初のモーダルより先に出す (新しく出た領域は最前面へ積まれるので、暗幕 → モーダルの順になる)。
        let mut scrim_shown = false;
        let mut ensure_scrim = |ctx: &egui::Context| {
            if !scrim_shown {
                widgets::show_scrim(ctx);
                scrim_shown = true;
            }
        };
        if let Some(pending) = next_event.filter(|_| event_shown) {
            ensure_scrim(ctx);
            modals.push(screens::event_modal_id());
            match screens::event_modal(ctx, &self.world, pending) {
                Some(EventAction::Choose { pending, option }) => {
                    self.ui_sfx(Sfx::Tap);
                    self.choose_event_option(pending, option);
                }
                Some(EventAction::Later(id)) => {
                    self.ui_sfx(Sfx::Tap);
                    self.events_later.insert(id);
                }
                None => {}
            }
        }

        self.track_left_focus();
        let attack_preview = self.attack_preview_at(self.selected);
        let commandable: Vec<UnitId> =
            self.selection.ids().iter().copied().filter(|&u| self.can_command_unit(u)).collect();
        // 外交の窓と仕事の窓が開いている間は、左の県パネルと部隊パネルを出さない。
        if !self.diplomacy_nav.is_open() && !self.project_nav.is_open() {
            let actions = hud::inspector(
                ctx,
                &InspectorCtx {
                    world: &self.world,
                    selected: self.selected,
                    selected_units: self.selection.ids(),
                    army_panel_open: self.army_panel_open,
                    mode: self.ui_mode,
                    player: self.player,
                    commandable: &commandable,
                    move_pick: self.move_pick,
                    screen,
                    compact,
                    left_focus: self.left_focus,
                    attack_preview,
                    breakdown: self.inspect.root_breakdown(),
                },
            );
            let opened = actions.iter().find_map(|a| match a {
                InspectorAction::OpenNation(_) => Some(Popup::Diplomacy),
                InspectorAction::OpenProjects(_) => Some(Popup::Projects),
                _ => None,
            });
            self.apply_inspector_actions(actions);
            if let Some(popup) = opened {
                self.close_other_popups(ctx, popup);
            }
        }

        if self.menu_open {
            let actions = screens::menu(
                ctx,
                &MenuCtx {
                    world: &self.world,
                    mode: self.ui_mode,
                    player: self.player,
                    saves: &self.menu_saves,
                    has_quicksave: gsg_core::vfs::is_file(&saves::quicksave_path(&self.saves_dir)),
                    ui_scale: self.ui_scale,
                    lang_pref: self.lang_pref,
                    auto_pause: self.auto_pause,
                    sfx: self.audio.settings,
                    top_offset: theme::TR_ROW2_TOP + theme::TR_ROW_H + theme::SPACE_XS,
                    web_scenario: self.web_scenarios(),
                    web_fullscreen: self.web_fullscreen(),
                },
            );
            if actions.contains(&MenuAction::ToggleFullscreen) {
                self.toggle_web_fullscreen(ctx);
            }
            self.apply_menu_actions(actions);
        }

        // M5c: 初回操作ガイド (非モーダル。モーダル・メニューの間は出さない)。
        if let (Some(page), false) = (self.guide.page, self.modal_active() || self.menu_open) {
            let action = ui::guide::card(ctx, page, self.guide.input);
            if action.is_some() {
                self.ui_sfx(Sfx::Tap);
            }
            match action {
                Some(GuideAction::Next) => self.guide.page = Some((page + 1).min(ui::guide::PAGES - 1)),
                Some(GuideAction::Back) => self.guide.page = Some(page.saturating_sub(1)),
                Some(GuideAction::Close) => self.close_guide(),
                None => {}
            }
        }

        // UI Rev4 Step 2: インスペクトカード。固定したカードがあればそれ、無ければホバーのプレビュー (同じ内容を同じ関数で作る)。
        // モーダルの裏には出さない。
        if !self.modal_active() {
            // 戦争が終わったら、その講和の見込みのページは古いので閉じる。
            let world = &self.world;
            self.inspect.retain(|p| match p {
                InspectPage::Peace { proposer, target, .. } | InspectPage::PeaceTerm { proposer, target, .. } => {
                    world.at_war(world.top_realm(*proposer), world.top_realm(*target))
                }
                // M6: 同盟の見込みのページは、自陣営が AI の相手へ計算済みの見込みを出せる間だけ残す
                // (同盟成立・戦争・停戦・待ち期間・上限などで不適格になれば閉じる)。
                InspectPage::Alliance { proposer, target } | InspectPage::AllianceTerm { proposer, target, .. } => {
                    self.player.is_some_and(|p| world.same_top_realm(p, *proposer))
                        && world.is_ai(world.top_realm(*target))
                        && ui::diplomacy::is_inspectable_verdict(&gsg_core::alliance_acceptance(world, *proposer, *target))
                }
                // M7d-2: データの読み直しで無くなった施設と県のページは閉じる。
                InspectPage::Buildings { province, .. } => ui::buildings::page_is_current(world, *province, None),
                InspectPage::Building { province, place, building } => {
                    ui::buildings::page_is_current(world, *province, Some((*place, *building)))
                }
                _ => true,
            });
            if self.inspect.is_open() {
                if compact {
                    // 圧縮レイアウトでは、メニュー・政策・履歴のどれかと同時には出さない (外交の窓は隠すだけ)。
                    self.menu_open = false;
                    self.decisions_open = false;
                    self.log_open = false;
                }
                if let Some(page) = self.inspect.current().cloned() {
                    let view = inspect::build(&self.world, &page, self.ui_mode);
                    let mode = CardMode::Pinned { can_back: self.inspect.can_back() };
                    match inspect::card(ctx, &view, compact, mode) {
                        CardAction::None => {}
                        CardAction::Close => self.inspect.close(),
                        CardAction::Back => self.inspect.back(),
                        CardAction::Select(next) => self.inspect.select(next),
                        CardAction::Go(next) => self.inspect.push(next),
                        // M7d-2: 施設の一覧から、その場所で始められるものの一覧へ。
                        CardAction::OpenProjects(place) => {
                            self.inspect.close();
                            self.project_nav.open(ui::projects::Page::Place(place));
                            self.close_other_popups(ctx, Popup::Projects);
                        }
                    }
                }
            } else if let Some(page) = self.inspect.preview() {
                let view = inspect::build(&self.world, &page, self.ui_mode);
                inspect::card(ctx, &view, compact, CardMode::Preview);
            }
        }

        if self.end_screen == EndScreen::Shown {
            if let Some(outcome) = self.world.match_outcome().copied() {
                ensure_scrim(ctx);
                modals.push(screens::end_screen_id());
                let actions = screens::end_screen(ctx, &self.world, &outcome, self.player, &self.territory());
                // 確認・共有ダイアログが開いている間は、背後の終局画面の操作を受け付けない。
                if self.confirm.is_none() && self.share_card.is_none() {
                    for a in actions {
                        self.ui_sfx(Sfx::Tap);
                        match a {
                            EndAction::Restart => self.confirm = Some(Confirm::Restart),
                            EndAction::Continue => self.dismiss_end_screen(),
                            EndAction::Share => self.open_share_card(Some(outcome)),
                        }
                    }
                }
            }
        } else if self.end_screen == EndScreen::Conquest {
            // 決着のあとに全土を制圧した祝い。決着そのものは World の match_outcome のまま。
            if let Some(side) = ui::outcome::total_conqueror(&self.world) {
                ensure_scrim(ctx);
                modals.push(screens::end_screen_id());
                let shown = gsg_core::MatchOutcome {
                    winner: Some(side),
                    reason: gsg_core::MatchEndReason::LandControl,
                    tick: self.world.clock().tick,
                };
                let actions = screens::end_screen(ctx, &self.world, &shown, self.player, &self.territory());
                if self.confirm.is_none() && self.share_card.is_none() {
                    for a in actions {
                        self.ui_sfx(Sfx::Tap);
                        match a {
                            EndAction::Restart => self.confirm = Some(Confirm::Restart),
                            EndAction::Continue => self.end_screen = EndScreen::ConquestDismissed,
                            EndAction::Share => self.open_share_card(Some(shown)),
                        }
                    }
                }
            } else {
                self.end_screen = EndScreen::ConquestDismissed;
            }
        } else if self.end_screen == EndScreen::PlayerDefeated {
            ensure_scrim(ctx);
            modals.push(screens::end_screen_id());
            let actions = screens::defeat_screen(ctx, &self.world, self.player, &self.territory());
            if self.confirm.is_none() && self.share_card.is_none() {
                for a in actions {
                    self.ui_sfx(Sfx::Tap);
                    match a {
                        EndAction::Restart => self.confirm = Some(Confirm::Restart),
                        EndAction::Continue => self.end_screen = EndScreen::PlayerDefeatedDismissed,
                        EndAction::Share => self.open_share_card(None),
                    }
                }
            }
        }

        if self.share_card.is_some() {
            ensure_scrim(ctx);
            modals.push(screens::share_modal_id());
        }
        self.show_share_modal(ctx);

        if let Some(confirm) = self.confirm {
            ensure_scrim(ctx);
            modals.push(screens::confirm_id());
            let (title, message, yes, danger) = match confirm {
                Confirm::DeclareWar(target) => (
                    ui::loc::t("hud.dip.declare_war", "宣戦布告"),
                    ui::diplomacy::declare_war_confirm_body(&self.world, self.player, target, self.ui_mode),
                    ui::loc::t("confirm.war.yes", "宣戦する"),
                    true,
                ),
                Confirm::BreakAlliance(target) => (
                    ui::loc::t("alliance.break", "同盟を破棄"),
                    ui::diplomacy::break_alliance_confirm_body(&self.world, target, self.ui_mode),
                    ui::loc::t("confirm.break_alliance.yes", "破棄する"),
                    true,
                ),
                Confirm::CancelProject { project, target } => (
                    ui::loc::t("projects.confirm.title", "中止の確認"),
                    ui::projects::cancel_confirm_body(&self.world, project, target, self.ui_mode),
                    ui::loc::t("projects.confirm.yes", "中止する"),
                    true,
                ),
                Confirm::Restart => (
                    ui::loc::t("menu.restart", "最初からやり直す"),
                    ui::loc::t("confirm.restart.body", "現在の対局を破棄して、陣営の選択からやり直します。セーブしていない進行は失われます。よろしいですか？"),
                    ui::loc::t("confirm.restart.yes", "やり直す"),
                    false,
                ),
                Confirm::Quit => (
                    ui::loc::t("menu.quit", "ゲームを終了"),
                    ui::loc::t("confirm.quit.body", "ゲームを終了します。セーブしていない進行は失われます。よろしいですか？"),
                    ui::loc::t("confirm.quit.yes", "終了する"),
                    true,
                ),
            };
            // 中止の確認は「中止する」と並ぶので、戻る側は「戻る」にする (ほかは「やめる」)。
            let no = match confirm {
                Confirm::CancelProject { .. } => ui::loc::t("projects.confirm.no", "戻る"),
                _ => ui::loc::t("confirm.cancel", "やめる"),
            };
            match screens::confirm_dialog(ctx, &title, &message, &yes, &no, danger) {
                Some(ConfirmResult::Yes) => self.resolve_confirm(true),
                Some(ConfirmResult::No) => self.resolve_confirm(false),
                None => {}
            }
        }

        // モーダル (国選択・終局・確認) の裏からトーストがはみ出さないようにする。
        if !self.modal_active() {
            self.show_toast(ctx, compact);
        }
        // 暗幕を最前面のモーダルの直下へ固定する (下位モーダルや背後パネルは暗幕の背後へ沈み、
        // 再表示・重ね表示・暗幕クリックのいずれでも最上位モーダルが必ず暗幕の上に載る)。
        let any_modal = !modals.is_empty();
        if let Some(&top) = modals.last() {
            widgets::raise_scrim_with_modal(ctx, top);
        }
        // 長押しで固定した小さなツールチップは、モーダルの上には出さない (暗幕の意味が無くなる)。
        if !any_modal {
            widgets::show_pinned_tip(ctx);
        }
    }

    pub(crate) fn resolve_confirm(&mut self, yes: bool) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        self.ui_sfx(Sfx::Tap);
        if !yes {
            return;
        }
        match confirm {
            Confirm::DeclareWar(target) => self.declare_war_on(target),
            Confirm::BreakAlliance(target) => self.break_alliance(target),
            Confirm::CancelProject { project, target } => self.cancel_project(project, target),
            Confirm::Restart => self.restart(),
            Confirm::Quit => self.quit_requested = true,
        }
    }

    pub(crate) fn open_share_card(&mut self, outcome: Option<gsg_core::MatchOutcome>) {
        self.share_card = Some(crate::share::ShareCardState::new(
            &self.world,
            outcome.as_ref(),
            self.player,
            self.assets_dir.as_deref(),
        ));
    }

    fn show_share_modal(&mut self, ctx: &egui::Context) {
        let Some(card) = self.share_card.as_mut() else {
            return;
        };
        if card.map_tex.is_none() {
            let size = [card.map.width as usize, card.map.height as usize];
            let img = egui::ColorImage::from_rgba_unmultiplied(size, &card.map.rgba);
            card.map_tex = Some(ctx.load_texture("gsg_share_map", img, egui::TextureOptions::LINEAR));
        }
        let is_web = cfg!(target_arch = "wasm32");
        #[cfg(target_arch = "wasm32")]
        let can_native = crate::web::can_native_share();
        #[cfg(not(target_arch = "wasm32"))]
        let can_native = false;

        let out = screens::share_modal(
            ctx,
            &self.world,
            &card.summary,
            card.map_tex.as_ref(),
            card.status.as_ref(),
            is_web,
            can_native,
        );
        card.card_rect = out.card_rect;

        for action in out.actions {
            match action {
                screens::ShareAction::Close => {
                    self.share_card = None;
                    return;
                }
                screens::ShareAction::OpenX => {
                    let url = card.summary.x_intent_url();
                    #[cfg(target_arch = "wasm32")]
                    crate::web::open_url(&url);
                    #[cfg(not(target_arch = "wasm32"))]
                    ctx.open_url(egui::OpenUrl::new_tab(url));
                    card.status = Some((
                        ui::loc::t("share.status.x_opened", "X の投稿画面を開きました（画像を貼り付けて投稿できます）"),
                        false,
                    ));
                }
                screens::ShareAction::OpenRepo => {
                    #[cfg(target_arch = "wasm32")]
                    crate::web::open_url(crate::share::REPO_URL);
                    #[cfg(not(target_arch = "wasm32"))]
                    ctx.open_url(egui::OpenUrl::new_tab(crate::share::REPO_URL));
                }
                screens::ShareAction::CopyText => {
                    ctx.copy_text(card.summary.copy_bundle_text());
                    card.status = Some((ui::loc::t("share.status.text_copied", "投稿文とリンクをコピーしました"), false));
                }
                screens::ShareAction::CopyImage => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        let flag = read_share_flag_bytes(self.assets_dir.as_deref(), card.summary.player_tag.as_deref());
                        card.status = Some((ui::loc::t("share.status.copying_image", "画像をクリップボードへコピーしています..."), false));
                        crate::web::copy_result_card(ctx, &card.summary, &card.map, &flag);
                    }
                }
                screens::ShareAction::SaveImage => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        let flag = read_share_flag_bytes(self.assets_dir.as_deref(), card.summary.player_tag.as_deref());
                        let name = format!("gsg_result_{}.png", self.world.clock().tick);
                        card.status = Some((ui::loc::t("share.status.saving_card", "結果カード画像を保存しています..."), false));
                        crate::web::download_result_card(ctx, &card.summary, &card.map, &flag, &name);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let rect = card.card_rect.unwrap_or_else(|| ctx.content_rect());
                        let ppp = ctx.pixels_per_point();
                        let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
                        let cb_slot = slot.clone();
                        ctx.request_screenshot(move |img| {
                            if let Ok(mut g) = cb_slot.lock() {
                                *g = Some(img);
                            }
                        });
                        card.pending_shot = Some((slot, rect, ppp));
                        card.status = Some((ui::loc::t("share.status.writing_image", "結果画像を書き出しています..."), false));
                        ctx.request_repaint();
                    }
                }
                screens::ShareAction::NativeShare => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        let flag = read_share_flag_bytes(self.assets_dir.as_deref(), card.summary.player_tag.as_deref());
                        card.status = Some((ui::loc::t("share.status.opening_sheet", "共有シートを開いています..."), false));
                        crate::web::native_share_result_card(ctx, &card.summary, &card.map, &flag);
                    }
                }
            }
        }
    }

    // ---- HUD サマリー情報 ----

    /// 表示言語に合わせたシナリオの呼び名 (`国` / `地方` / `県` / `資源`)。右下のマップ切替などに渡す。
    pub(crate) fn localized_labels(&self) -> gsg_core::scenario::Labels {
        gsg_core::scenario::Labels {
            realm: ui::loc::label_realm(&self.world),
            state: ui::loc::label_state(&self.world),
            province: ui::loc::label_province(&self.world),
            resource: ui::loc::label_resource(&self.world),
        }
    }

    pub(crate) fn player_bar(&self) -> Option<PlayerBar> {
        let p = self.player?;
        let realm = self.world.realm(p)?;
        let world = &self.world;
        let rules = &world.scenario().rules;
        let resource = world.resources_enabled().then(|| ResourceBar {
            id: world.catalog.resource(ResourceId(0)).map_or_else(|| "main".to_string(), |x| x.id.clone()),
            label: ui::loc::label_resource(world),
            stockpile: ui::format_fixed1(world.stockpile(p)),
            income: format!("+{}", ui::format_fixed1(world.daily_income(p))),
            // M5a: 編成費は修正値込み。
            recruit_cost: ui::hud::amounts_text(world, &world.recruit_costs(p, UnitTypeId(0))),
            breakdown: ui::has_breakdowns(world),
            extras: (1..world.catalog.resources.len())
                .map(|i| {
                    let r = ResourceId(i as u16);
                    ui::hud::ExtraResource {
                        id: world.catalog.resource(r).map_or_else(String::new, |x| x.id.clone()),
                        resource: r,
                        label: ui::loc::resource_name_of(world, i).unwrap_or_default(),
                        stockpile: ui::format_fixed1(world.stockpile_of(p, r)),
                        income: format!("+{}", ui::format_fixed1(world.daily_income_of(p, r))),
                    }
                })
                .collect(),
        });
        let count = world.side_land_counts().get(usize::from(p.0)).copied().unwrap_or(0);
        let total = world.land_province_count();
        let ratio = world.side_land_ratio(p);
        let (target, progress, days_left) = match rules.victory_land_ratio {
            Some(v) if v > Fixed::ZERO => {
                let progress = (ratio.raw() as f32 / v.raw() as f32).clamp(0.0, 1.0);
                let days_left = rules.max_days.map(|m| u64::from(m).saturating_sub(world.clock().day_index()));
                (Some(ui::format_percent1(v).replace(".0%", "%")), Some(progress), days_left)
            }
            _ => (None, None, None),
        };
        let enemies = self
            .top_realms()
            .into_iter()
            .filter(|&r| r != p && world.at_war(p, r))
            .filter_map(|r| {
                Some(ui::hud::EnemyFlag {
                    realm: r,
                    tag: world.realm(r)?.tag.clone(),
                    name: ui::loc::realm_name(world, r)?,
                    color: ui::realm_color(world, r),
                })
            })
            .collect();
        let own_units: Vec<_> = world.units().iter().filter(|u| world.same_top_realm(p, u.owner)).collect();
        let unit_count = own_units.len();
        let avg_strength_pct = if unit_count == 0 {
            0
        } else {
            let sum: i128 = own_units.iter().map(|u| i128::from(u.strength.raw())).sum();
            let max_sum: i128 = own_units
                .iter()
                .map(|u| i128::from(world.catalog.unit_type(u.unit_type).max_strength.raw()))
                .sum::<i128>()
                .max(1);
            let pct = (sum * 100) / max_sum;
            pct.clamp(0, 100) as u8
        };
        let battle_count = world
            .battles()
            .iter()
            .filter(|b| {
                world.same_top_realm(p, world.province_owner(b.province))
                    || world.province(b.province).and_then(|q| q.controller).is_some_and(|c| world.same_top_realm(p, c))
                    || b.attackers.iter().chain(&b.defenders).any(|&id| world.unit(id).is_some_and(|u| world.same_top_realm(p, u.owner)))
            })
            .count();

        Some(PlayerBar {
            realm: p,
            tag: realm.tag.clone(),
            name: ui::loc::realm_name_of(realm),
            color: ui::realm_color(world, p),
            resource,
            land: LandBar {
                province_label: ui::loc::label_province(world),
                counts: format!("{count}/{total}"),
                ratio: ui::format_percent1(ratio),
                target,
                progress,
                days_left,
            },
            unit_count,
            battle_count,
            avg_strength_pct,
            enemies,
        })
    }

    pub(crate) fn top_bar_state(&self) -> hud::TopBarState {
        hud::TopBarState {
            player: self.player_bar(),
            no_player_label: if self.phase == Phase::NationSelect {
                ui::loc::t("hud.no_realm", "陣営未選択")
            } else {
                ui::loc::t("hud.spectating", "観戦")
            },
            datetime_text: self.world.format_datetime(),
            paused: self.tick_driver.paused,
            speed: self.tick_driver.speed,
            menu_open: self.menu_open,
            mode: self.ui_mode,
            army_visible: self.army_panel_open || !self.selection.is_empty(),
            diplomacy_open: self.diplomacy_nav.is_open(),
            decisions_open: self.decisions_open,
            projects: self.player.filter(|_| ui::projects::enabled(&self.world)).map(|p| {
                (ui::projects::title(&self.world), self.world.active_projects(p).count())
            }),
            projects_open: self.project_nav.is_open(),
            decisions: self.world.scripted().is_present().then(|| {
                self.player
                    .map_or(0, |p| self.world.pending_events().iter().filter(|e| e.realm == p).count())
            }),
            log_open: self.log_open,
            total_battles: self.world.battles().len(),
            compact: false,
            breakdown: self.inspect.root_breakdown(),
            dev: DevBar {
                console_open: self.console.open,
                show_adjacency: self.show_adjacency_overlay,
                zoom: self.camera.zoom,
                stats: self.gpu_stats,
                state_hash: self.ui_mode.is_developer().then(|| self.world.state_hash()),
            },
        }
    }

    pub(crate) fn finish_move_pick(&mut self, to: ProvinceId) {
        self.move_pick = false;
        if to.0 != 0 {
            self.order_selected_units_move(to);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn read_share_flag_bytes(assets_dir: Option<&Path>, tag: Option<&str>) -> Vec<u8> {
    let (Some(dir), Some(tag)) = (assets_dir, tag) else {
        return Vec::new();
    };
    let path = dir.join("gfx").join("flags").join(format!("{tag}.png"));
    gsg_core::vfs::read(&path).unwrap_or_default()
}
