//! 対局の進行 (国選択 → プレイ → 終局)、セーブ / ロード、編成・宣戦・ユニット命令、通知ログ。
//!
//! 表示状態 (`Phase` / `EndScreen` / 選択 / メニュー / 通知) は `GsgApp` が持ち、`World` には持たせない。
//! `World` を変えるのは必ず `SimCommand` (`apply_command`) か `step_n` と、`apply_save` だけで、
//! UI の状態を切り替えても `state_hash` は変わらない。

use std::path::Path;

use eframe::egui;
use gsg_core::{
    CommandError, Fixed, ProvinceId, RealmId, SimCommand, TickUnit, UnitId, WorldEvent,
};

use crate::ui::hud::{self, DevBar, InspectorAction, InspectorCtx, LandBar, MapStripState, Notice, PlayerBar, ResourceBar};
use crate::ui::screens::{self, ConfirmResult, EndAction, MenuAction, MenuCtx, NationAction};
use crate::ui::console::LogKind;
use crate::ui::{self, theme, UiMode};
use crate::{event_note, saves, AppCommand, GsgApp};

/// 対局の進行フェーズ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// 操作する陣営を選ぶ画面 (時間は進まない)。
    NationSelect,
    Playing,
}

/// 確認が必要な操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    DeclareWar(RealmId),
    Restart,
}

/// 終局画面の状態。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EndScreen {
    /// まだ決着していない (決着したら自動で `Shown` にして一時停止する)。
    #[default]
    None,
    Shown,
    /// 「観戦を続ける」で閉じた、またはロードした決着済みのセーブ。
    Dismissed,
}

/// 通知を残す最大件数。
pub const NOTICE_CAP: usize = 64;
/// 自陣営に関係する通知を、関係のない通知より優先して 1 行ログに出し続ける日数。
pub const PRIORITY_HOLD_DAYS: u64 = 3;

impl GsgApp {
    // ---- 通知 ----

    /// 通知を足す。`minor` は「プレイヤーに直接関係しない (AI 同士の出来事など)」。
    pub(crate) fn push_notice(&mut self, text: impl Into<String>, error: bool, minor: bool) {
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
        self.notices.push_back(notice);
    }

    /// プレイヤー向けの通知 (1 行ログに出る)。
    pub(crate) fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.push_notice(text, error, false);
    }

    /// 最新の通知。
    #[cfg(test)]
    pub(crate) fn last_notice(&self) -> Option<&Notice> {
        self.notices.back()
    }

    /// 1 行ログに出す通知。自陣営に関係する通知が直近 [`PRIORITY_HOLD_DAYS`] 日以内にあれば、
    /// それより新しい「関係のない通知」ではなく関係する方を出し続ける。
    pub(crate) fn strip_notice(&self) -> Option<&Notice> {
        let newest = self.notices.back()?;
        if !newest.minor {
            return Some(newest);
        }
        let per_day = match self.world.clock().tick_unit {
            TickUnit::Hour => 24,
            TickUnit::Day => 1,
        };
        let hold = PRIORITY_HOLD_DAYS * per_day;
        match self.notices.iter().rev().find(|n| !n.minor) {
            Some(relevant) if newest.tick.saturating_sub(relevant.tick) <= hold => Some(relevant),
            _ => Some(newest),
        }
    }

    // ---- 操作する陣営 ----

    /// 操作する陣営の最上位 Realm と同じ陣営か。
    pub(crate) fn is_player_side(&self, realm: RealmId) -> bool {
        self.player.is_some_and(|p| self.world.same_top_realm(p, realm))
    }

    /// そのユニットに命令できるか: 自陣営のユニット、または開発者モード (任意のユニット)。
    pub(crate) fn can_command_unit(&self, unit: UnitId) -> bool {
        self.world
            .unit(unit)
            .is_some_and(|u| self.ui_mode.is_developer() || self.is_player_side(u.owner))
    }

    /// 最上位 Realm (傀儡でない、無所属でない) を `RealmId` 昇順で。
    pub(crate) fn top_realms(&self) -> Vec<RealmId> {
        self.world
            .realms
            .iter()
            .filter(|r| r.id.0 != 0 && r.parent.is_none())
            .map(|r| r.id)
            .collect()
    }

    /// タグ (大文字小文字を区別しない) から最上位 Realm を探す (傀儡なら宗主)。
    pub(crate) fn find_top_realm(&self, tag: &str) -> Option<RealmId> {
        let id = self
            .world
            .realm_by_tag(tag)
            .or_else(|| self.world.realm_by_tag(&tag.to_uppercase()))
            .filter(|r| r.0 != 0)?;
        Some(self.world.top_realm(id))
    }

    /// `player` の陣営以外を AI 担当にし (`SetRealmAi`)、`player` を操作する陣営にする。
    /// `None` は全陣営 AI (観戦)。コマンドは `apply_command` を通すので、ルール違反は起きない。
    pub(crate) fn assign_player(&mut self, player: Option<RealmId>) {
        let side = player.map(|p| self.world.top_realm(p));
        let ids: Vec<RealmId> = self.world.realms.iter().filter(|r| r.id.0 != 0).map(|r| r.id).collect();
        for id in ids {
            let want_ai = side.is_none_or(|s| self.world.top_realm(id) != s);
            if self.world.is_ai(id) != want_ai {
                let _ = self.world.apply_command(SimCommand::SetRealmAi { realm: id, enabled: want_ai });
            }
        }
        self.player = side;
        self.move_pick = false;
        self.player_units.clear();
    }

    /// 対局を始める (国選択の「開始」・`--player`・開発者モードの観戦)。時間は止めたまま。
    pub(crate) fn begin_match(&mut self, player: Option<RealmId>) {
        self.assign_player(player);
        self.phase = Phase::Playing;
        self.tick_driver.paused = true;
        self.selected = ProvinceId(0);
        self.selection.clear();
        self.end_screen = EndScreen::None;
        let text = match self.player.and_then(|p| self.world.realm(p)) {
            Some(r) => format!("{}で対局を開始しました", r.name),
            None => "観戦を開始しました (全陣営を AI が担当します)".to_string(),
        };
        self.notify(text, false);
    }

    /// ロードした状態から操作する陣営を推定する: AI 担当でない最上位 Realm が 1 つだけならそれ、
    /// 無ければ観戦、複数あれば今の指定を維持する。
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

    /// 決着したら自動で一時停止して終局画面を出す (一度だけ)。
    pub(crate) fn check_match_end(&mut self) {
        if self.end_screen == EndScreen::None && self.world.match_outcome().is_some() {
            self.end_screen = EndScreen::Shown;
            self.tick_driver.paused = true;
        }
    }

    /// 画面全体を覆う確認・選択が出ているか (出ている間は地図とショートカットの操作を受け付けない)。
    pub(crate) fn modal_active(&self) -> bool {
        self.phase == Phase::NationSelect || self.end_screen == EndScreen::Shown || self.confirm.is_some()
    }

    // ---- セーブ / ロード ----

    pub(crate) fn quick_save(&mut self) {
        let path = saves::quicksave_path(&self.saves_dir);
        self.save_to(&path, "クイックセーブしました");
    }

    pub(crate) fn quick_load(&mut self) {
        let path = saves::quicksave_path(&self.saves_dir);
        self.load_file(&path);
    }

    pub(crate) fn save_new(&mut self) {
        let path = saves::new_save_path(&self.saves_dir, self.world.clock().tick);
        self.save_to(&path, "セーブしました");
    }

    fn save_to(&mut self, path: &Path, ok_text: &str) {
        match saves::write_save(&self.world, path) {
            Ok(()) => {
                self.console.push(LogKind::Success, format!("セーブしました: {}", path.display()));
                self.notify(ok_text, false);
                self.refresh_saves();
            }
            Err(e) => {
                self.console.push(LogKind::Error, format!("セーブに失敗しました: {e}"));
                self.notify(format!("セーブに失敗しました: {e}"), true);
            }
        }
    }

    /// ロードする。失敗したら理由を出して現在の状態を保つ (`apply_save` は失敗時に何も変えない)。
    pub(crate) fn load_file(&mut self, path: &Path) {
        match saves::load_save(&mut self.world, path) {
            Ok(()) => {
                self.after_load();
                self.console.push(LogKind::Success, format!("ロードしました: {}", path.display()));
                self.notify("ロードしました", false);
            }
            Err(f) => {
                self.console.push(LogKind::Error, format!("ロードに失敗しました: {}", f.detail));
                self.notify(format!("ロードに失敗しました: {}", f.player), true);
            }
        }
    }

    /// ロード後の表示状態の整え直し (時間は止める。決着済みなら終局画面は出さない)。
    fn after_load(&mut self) {
        self.validate_ids();
        self.active_path = None;
        self.move_pick = false;
        self.confirm = None;
        self.menu_open = false;
        self.log_open = false;
        self.phase = Phase::Playing;
        self.tick_driver.paused = true;
        self.player_units.clear();
        self.end_screen = if self.world.match_outcome().is_some() { EndScreen::Dismissed } else { EndScreen::None };
        self.infer_player();
    }

    pub(crate) fn refresh_saves(&mut self) {
        self.menu_saves = saves::list_saves(&self.saves_dir);
    }

    /// 最初からやり直す: シナリオを読み直し、国選択へ戻る (前に選んだ陣営を初期選択にする)。
    pub(crate) fn restart(&mut self) {
        let Some(dir) = self.assets_dir.clone() else {
            self.notify("やり直せません (シナリオのフォルダが不明です)", true);
            return;
        };
        match gsg_core::load_from_dir_with_warnings(&dir) {
            Ok((world, _warnings)) => {
                let previous = self.player;
                self.world = world;
                self.camera.set_wrap(self.world.wrap_x, self.world.wrap_y);
                self.selected = ProvinceId(0);
                self.hovered = ProvinceId(0);
                self.selection.clear();
                self.active_path = None;
                self.move_pick = false;
                self.confirm = None;
                self.menu_open = false;
                self.log_open = false;
                self.end_screen = EndScreen::None;
                self.player = None;
                self.player_units.clear();
                self.notices.clear();
                self.tick_driver.paused = true;
                self.phase = Phase::NationSelect;
                self.nation_choice = previous.or_else(|| self.top_realms().first().copied());
                self.console.push(LogKind::Success, format!("シナリオを読み直しました: {}", dir.display()));
            }
            Err(e) => {
                self.console.push(LogKind::Error, format!("やり直しに失敗しました: {}", ui::error_chain(&e)));
                self.notify("やり直しに失敗しました (現在の対局を続けます)", true);
            }
        }
    }

    // ---- 編成・宣戦・ユニット命令 ----

    /// 部隊を編成する (`RecruitUnit`)。結果は通知とコンソール。
    pub(crate) fn recruit_at(&mut self, owner: RealmId, province: ProvinceId) {
        match self.world.apply_command(SimCommand::RecruitUnit { owner, province }) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.report_tick_events(&result.events);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                let text = match e {
                    CommandError::InsufficientStockpile { .. } => {
                        format!("{}が足りません", self.world.scenario().labels.resource)
                    }
                    CommandError::BattleInProgress(_) => "戦闘中のため編成できません".to_string(),
                    CommandError::ProvinceNotOwned { .. } => "占領地では編成できません".to_string(),
                    _ => "編成できませんでした".to_string(),
                };
                self.notify(text, true);
            }
        }
    }

    /// 宣戦布告する (`DeclareWar`)。操作する陣営が無いときは何もしない。
    pub(crate) fn declare_war_on(&mut self, target: RealmId) {
        let Some(player) = self.player else {
            return;
        };
        match self.world.apply_command(SimCommand::DeclareWar { a: player, b: target }) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.report_tick_events(&result.events);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                self.notify("宣戦布告できませんでした", true);
            }
        }
    }

    /// 選択中ユニットの移動を中止する (`StopUnit`)。
    pub(crate) fn stop_unit(&mut self, unit: UnitId) {
        if !self.can_command_unit(unit) {
            self.notify("他国のユニットには命令できません", true);
            return;
        }
        match self.world.apply_command(SimCommand::StopUnit { unit }) {
            Ok(result) => {
                self.console.push(LogKind::Success, result.message);
                self.notify("移動を中止しました", false);
            }
            Err(e) => {
                self.console.push(LogKind::Error, ui::error_chain(&e));
                self.notify("移動を中止できませんでした", true);
            }
        }
    }

    /// 選択中の命令できるユニットすべての移動を中止する (`StopUnit`)。結果は 1 行にまとめて通知する。
    pub(crate) fn stop_selected_units(&mut self) {
        let targets: Vec<UnitId> = self
            .selection
            .ids()
            .iter()
            .copied()
            .filter(|&u| self.can_command_unit(u) && self.world.unit(u).is_some_and(|x| x.movement.is_some()))
            .collect();
        if targets.is_empty() {
            self.notify("他国のユニットには命令できません", true);
            return;
        }
        let mut stopped = 0usize;
        for unit in targets {
            match self.world.apply_command(SimCommand::StopUnit { unit }) {
                Ok(result) => {
                    self.console.push(LogKind::Success, result.message);
                    stopped += 1;
                }
                Err(e) => self.console.push(LogKind::Error, ui::error_chain(&e)),
            }
        }
        if stopped == 0 {
            self.notify("移動を中止できませんでした", true);
        } else if stopped == 1 {
            self.notify("移動を中止しました", false);
        } else {
            self.notify(format!("{stopped} 部隊の移動を中止しました"), false);
        }
    }

    // ---- イベントの通知 ----

    /// 自陣営に関係するイベントか (関係しなければ 1 行ログでは優先度を下げる)。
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

    /// 時間を進める前に、自陣営のユニットの ID を控える (壊滅したユニットが自陣営のものだったか判定するため)。
    pub(crate) fn snapshot_player_units(&mut self) {
        self.player_units = self
            .world
            .units()
            .iter()
            .filter(|u| self.is_player_side(u.owner))
            .map(|u| u.id)
            .collect();
    }

    /// tick 処理 (と AI の行動) のイベントを、コンソールと 1 行ログへ出す。
    ///
    /// コンソールは常に内部 ID つきの文面、1 行ログは現在の表示モードの文面にする。ユニットのイベント
    /// (移動停止・壊滅・追い出し・退却) は自陣営のユニットか選択中のユニットだけ。戦闘・宣戦・編成・決着は
    /// すべて残し、自陣営に関係しないもの (AI 同士など) は `minor` にして優先度を下げる。
    pub(crate) fn report_tick_events(&mut self, events: &[WorldEvent]) {
        for e in events {
            let (kind, error, is_unit) = match *e {
                WorldEvent::UnitMoveBlocked { .. } => (LogKind::Error, true, true),
                WorldEvent::BattleStarted { .. } => (LogKind::Error, true, false),
                WorldEvent::BattleEnded { .. } => (LogKind::Success, false, false),
                WorldEvent::UnitDestroyed { .. } => (LogKind::Error, true, true),
                WorldEvent::UnitExpelled { .. } => (LogKind::Info, false, true),
                WorldEvent::UnitRetreated { .. } => (LogKind::Error, true, true),
                WorldEvent::UnitRecruited { .. } => (LogKind::Info, false, false),
                WorldEvent::MatchEnded { .. } => (LogKind::Success, false, false),
                // 宣戦はコンソールにも 1 行ログにも出す (外部コマンドの宣戦はコンソールの結果文でも出る)。
                WorldEvent::WarDeclared { .. } => (LogKind::Error, true, false),
                // AI 担当の切り替えは外部コマンドの結果文で分かるので、ここでは扱わない。
                WorldEvent::AiCommandFailed { .. } => (LogKind::Error, false, false),
                _ => continue,
            };
            if let Some(text) = event_note(&self.world, e, UiMode::Developer) {
                self.console.push(kind, text);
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
    }

    // ---- 画面の部品から返ってきた操作 ----

    pub(crate) fn apply_hud_actions(&mut self, ctx: &egui::Context, actions: Vec<hud::HudAction>) {
        use hud::HudAction;
        for action in actions {
            match action {
                HudAction::SetMapMode(mode) => self.set_map_mode(mode),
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
                        self.refresh_saves();
                    }
                }
            }
        }
    }

    pub(crate) fn apply_inspector_actions(&mut self, actions: Vec<InspectorAction>) {
        for action in actions {
            match action {
                InspectorAction::SetTab(tab) => self.inspector_tab = tab,
                InspectorAction::Close => {
                    self.selected = ProvinceId(0);
                    self.selection.clear();
                    self.move_pick = false;
                }
                InspectorAction::Recruit { owner, province } => self.recruit_at(owner, province),
                InspectorAction::DeclareWar(target) => self.confirm = Some(Confirm::DeclareWar(target)),
                InspectorAction::PickMoveTarget => {
                    self.move_pick = self.selection.ids().iter().any(|&u| self.can_command_unit(u));
                }
                InspectorAction::CancelMovePick => self.move_pick = false,
                InspectorAction::StopUnit(unit) => self.stop_unit(unit),
                InspectorAction::StopSelected => self.stop_selected_units(),
                InspectorAction::NarrowTo(unit) => {
                    self.selection.set_single(unit);
                    self.move_pick = false;
                }
            }
        }
    }

    fn apply_menu_actions(&mut self, actions: Vec<MenuAction>) {
        for action in actions {
            match action {
                MenuAction::QuickSave => self.quick_save(),
                MenuAction::QuickLoad => self.quick_load(),
                MenuAction::SaveNew => self.save_new(),
                MenuAction::LoadFile(path) => self.load_file(&path),
                MenuAction::Restart => self.confirm = Some(Confirm::Restart),
                MenuAction::ToggleDevMode => {
                    self.run_app_command(AppCommand::ToggleDevMode, false);
                }
                MenuAction::Close => self.menu_open = false,
                MenuAction::Spectate => self.begin_match(None),
                MenuAction::PlayAs(realm) => self.begin_match(Some(realm)),
            }
        }
    }

    /// 全体の確認・選択・メニューなど、地図の上に重ねる要素を描いて、押された操作を反映する。
    pub(crate) fn show_overlays(&mut self, ctx: &egui::Context) {
        let strip = hud::map_mode_strip(
            ctx,
            &MapStripState { map_mode: self.map_mode, labels: self.world.scenario().labels.clone() },
        );
        self.apply_hud_actions(ctx, strip);

        if self.phase == Phase::NationSelect {
            let actions = screens::nation_select(ctx, &self.world, self.nation_choice, self.ui_mode);
            for a in actions {
                match a {
                    NationAction::Choose(r) => self.nation_choice = Some(r),
                    NationAction::Start(r) => self.begin_match(Some(r)),
                    NationAction::Spectate => self.begin_match(None),
                }
            }
            return;
        }

        let latest = self.strip_notice().cloned();
        let history: Vec<Notice> = {
            let skip = self.notices.len().saturating_sub(hud::LOG_HISTORY_ROWS);
            self.notices.iter().skip(skip).cloned().collect()
        };
        let history_refs: Vec<&Notice> = history.iter().collect();
        if hud::log_strip(ctx, latest.as_ref(), &history_refs, self.log_open) {
            self.log_open = !self.log_open;
        }

        let commandable: Vec<UnitId> =
            self.selection.ids().iter().copied().filter(|&u| self.can_command_unit(u)).collect();
        let actions = hud::inspector(
            ctx,
            &InspectorCtx {
                world: &self.world,
                selected: self.selected,
                selected_units: self.selection.ids(),
                tab: self.inspector_tab,
                mode: self.ui_mode,
                player: self.player,
                commandable: &commandable,
                move_pick: self.move_pick,
            },
        );
        self.apply_inspector_actions(actions);

        if self.menu_open {
            let top_offset = theme::BAR_H + if self.ui_mode.is_developer() { theme::STRIP_H } else { 0.0 };
            let actions = screens::menu(
                ctx,
                &MenuCtx {
                    world: &self.world,
                    mode: self.ui_mode,
                    player: self.player,
                    saves: &self.menu_saves,
                    has_quicksave: saves::quicksave_path(&self.saves_dir).is_file(),
                    top_offset,
                },
            );
            self.apply_menu_actions(actions);
        }

        if let Some(confirm) = self.confirm {
            let (title, message, yes, danger) = match confirm {
                Confirm::DeclareWar(target) => (
                    "宣戦布告".to_string(),
                    format!(
                        "{}に宣戦布告します。この対局では講和できません。よろしいですか？",
                        ui::realm_display(&self.world, target, self.ui_mode)
                    ),
                    "宣戦する",
                    true,
                ),
                Confirm::Restart => (
                    "最初からやり直す".to_string(),
                    "現在の対局を破棄して、陣営の選択からやり直します。セーブしていない進行は失われます。よろしいですか？"
                        .to_string(),
                    "やり直す",
                    false,
                ),
            };
            match screens::confirm_dialog(ctx, &title, &message, yes, danger) {
                Some(ConfirmResult::Yes) => self.resolve_confirm(true),
                Some(ConfirmResult::No) => self.resolve_confirm(false),
                None => {}
            }
        }

        if self.end_screen == EndScreen::Shown {
            if let Some(outcome) = self.world.match_outcome().copied() {
                for a in screens::end_screen(ctx, &self.world, &outcome, self.player) {
                    match a {
                        EndAction::Restart => self.restart(),
                        EndAction::Continue => self.end_screen = EndScreen::Dismissed,
                    }
                }
            }
        }
    }

    /// 確認ダイアログの答えを反映する。「はい」のときだけ、確認していた操作を実行する。
    pub(crate) fn resolve_confirm(&mut self, yes: bool) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        if !yes {
            return;
        }
        match confirm {
            Confirm::DeclareWar(target) => self.declare_war_on(target),
            Confirm::Restart => self.restart(),
        }
    }

    // ---- 上部バーに出す情報 ----

    /// 操作する陣営の上部バー用の情報。
    pub(crate) fn player_bar(&self) -> Option<PlayerBar> {
        let p = self.player?;
        let realm = self.world.realm(p)?;
        let world = &self.world;
        let rules = &world.scenario().rules;
        let resource = world.resources_enabled().then(|| ResourceBar {
            label: world.scenario().labels.resource.clone(),
            stockpile: ui::format_fixed1(world.stockpile(p)),
            income: format!("+{}/日", ui::format_fixed1(world.daily_income(p))),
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
            .filter_map(|r| world.realm(r).map(|x| x.name.clone()))
            .collect();
        Some(PlayerBar {
            name: realm.name.clone(),
            color: ui::realm_color(world, p),
            resource,
            land: LandBar {
                counts: format!("{count}/{total}"),
                ratio: ui::format_percent1(ratio),
                target,
                progress,
                days_left,
            },
            enemies,
        })
    }

    pub(crate) fn top_bar_state(&self) -> hud::TopBarState {
        hud::TopBarState {
            player: self.player_bar(),
            no_player_label: if self.phase == Phase::NationSelect { "陣営未選択" } else { "観戦" },
            datetime_text: self.world.format_datetime(),
            paused: self.tick_driver.paused,
            speed: self.tick_driver.speed,
            menu_open: self.menu_open,
            mode: self.ui_mode,
            dev: DevBar {
                console_open: self.console.open,
                show_adjacency: self.show_adjacency_overlay,
                zoom: self.camera.zoom,
                stats: self.gpu_stats,
                // `state_hash` は全状態を走査するので、表示する開発者モードのときだけ計算する。
                state_hash: self.ui_mode.is_developer().then(|| self.world.state_hash()),
            },
        }
    }

    /// 地図を左クリックしたときの、「移動先を選ぶ」中の扱い: そのプロヴィンスへ移動を命令して選択モードを終える。
    pub(crate) fn finish_move_pick(&mut self, to: ProvinceId) {
        self.move_pick = false;
        if to.0 != 0 {
            self.order_selected_units_move(to);
        }
    }
}
