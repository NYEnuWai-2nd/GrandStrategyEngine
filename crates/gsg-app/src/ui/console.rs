//! 内部コンソール。
//!
//! - `F1` (JIS 配列・IME でも安全) / `` ` `` (US 互換) で開閉。開いた瞬間に入力欄へフォーカス。
//! - `Enter` で実行、`↑`/`↓` で履歴、`Tab` で補完 (共通接頭辞 + 候補ヒント)。
//! - 実行は 2 段パース ([`crate::app_command::parse_input`]): まず `AppCommand` / `help` / `clear`、
//!   一致しなければ `gsg_core` の `SimCommand` / `Query`。`SimCommand` はここで
//!   [`gsg_core::World::apply_command`] に適用し、`AppCommand` と経路問い合わせは
//!   [`SubmitOutcome`] で `GsgApp` へ委譲する。失敗してもクラッシュせず赤ログ。

use eframe::egui::{self, Color32, Key, Modifiers, RichText};

use super::theme;
use gsg_core::{ProvinceId, Query, RealmId, ReplayRecorder, World};

use crate::app_command::{autocomplete_candidates, help_text, parse_input, AppCommand, ConsoleInput};

/// ログ行の種類 (表示色)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogKind {
    /// ユーザー入力のエコー。
    Input,
    /// 成功 (緑)。
    Success,
    /// 失敗 (赤)。
    Error,
    /// ヘルプ (シアン)。
    Help,
    /// 情報 (白)。
    Info,
}

impl LogKind {
    fn color(self) -> Color32 {
        match self {
            LogKind::Input => theme::TEXT_SECONDARY,
            LogKind::Success => theme::SUCCESS_TEXT,
            LogKind::Error => theme::DANGER_TEXT,
            LogKind::Help => theme::ACCENT,
            LogKind::Info => theme::TEXT_PRIMARY,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    pub kind: LogKind,
    pub text: String,
}

/// コンソールから `GsgApp` へ委譲する経路オーバーレイ操作 (`Pathfinder` はアプリ側が保持する)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathOverlayCmd {
    /// `path <from> <to> [same_owner]`
    Find {
        from: ProvinceId,
        to: ProvinceId,
        same_owner: bool,
    },
    /// `path clear`
    Clear,
}

/// [`Console::submit`] の結果。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubmitOutcome {
    /// `SimCommand` が成功してワールドが変更された。
    pub world_changed: bool,
    /// 領土 (所有国・占領国) が変わった可能性がある (保持中の経路の再計算が必要)。
    pub territory_changed: bool,
    /// アプリ側で実行すべき経路操作。
    pub path_cmd: Option<PathOverlayCmd>,
    /// アプリ側で実行すべき `AppCommand` (マップモード・再生制御・リロード・ティック進行)。
    pub app_cmd: Option<AppCommand>,
}

const MAX_LOG_LINES: usize = 1000;
const MAX_HISTORY: usize = 200;

pub struct Console {
    pub open: bool,
    pub input: String,
    log: Vec<LogLine>,
    history: Vec<String>,
    /// 履歴ナビゲーション中の位置 (`None` = 新規入力中)。
    history_pos: Option<usize>,
    /// 履歴に入る前に入力していた文字列。
    draft: String,
    /// Tab 補完候補のヒント。
    hint: Option<String>,
    request_focus: bool,
    cursor_to_end: bool,
}

impl Default for Console {
    fn default() -> Self {
        Self {
            open: false,
            input: String::new(),
            log: vec![LogLine {
                kind: LogKind::Help,
                text: "GrandStrategyEngine コンソール — `help` でコマンド一覧、Tab で補完、↑↓ で履歴".into(),
            }],
            history: Vec::new(),
            history_pos: None,
            draft: String::new(),
            hint: None,
            request_focus: false,
            cursor_to_end: false,
        }
    }
}

/// 候補群の共通接頭辞 (文字境界安全)。
pub fn common_prefix(items: &[String]) -> String {
    let Some((first, rest)) = items.split_first() else {
        return String::new();
    };
    let mut prefix = first.as_str();
    for other in rest {
        // 最初に食い違う文字の位置。食い違いが無ければ短い方が長い方の接頭辞なので、その長さ。
        let end = prefix
            .char_indices()
            .zip(other.chars())
            .find(|((_, a), b)| a != b)
            .map_or(prefix.len().min(other.len()), |((i, _), _)| i);
        prefix = &prefix[..end];
    }
    prefix.to_string()
}

impl Console {
    pub fn input_id() -> egui::Id {
        egui::Id::unique("gsg_console_input")
    }

    pub fn push(&mut self, kind: LogKind, text: impl Into<String>) {
        let text = text.into();
        for line in text.lines() {
            self.log.push(LogLine {
                kind,
                text: line.to_string(),
            });
        }
        if self.log.len() > MAX_LOG_LINES {
            let excess = self.log.len() - MAX_LOG_LINES;
            self.log.drain(..excess);
        }
    }

    pub fn last_log(&self) -> Option<&LogLine> {
        self.log.last()
    }

    /// ログの全行 (古い順)。
    #[cfg(test)]
    pub fn log_texts(&self) -> Vec<&str> {
        self.log.iter().map(|l| l.text.as_str()).collect()
    }

    #[cfg(test)]
    pub fn log_len(&self) -> usize {
        self.log.len()
    }

    pub fn set_open(&mut self, ctx: &egui::Context, open: bool) {
        self.open = open;
        if open {
            self.request_focus = true;
        } else {
            ctx.memory_mut(|m| m.surrender_focus(Self::input_id()));
        }
    }

    pub fn toggle(&mut self, ctx: &egui::Context) {
        self.set_open(ctx, !self.open);
    }

    /// `F1` / `` ` `` による開閉。UI 描画より前 (TextEdit がキーを読む前) に呼ぶこと。
    pub fn handle_toggle_keys(&mut self, ctx: &egui::Context) {
        let (f1, backtick) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::F1),
                i.consume_key(Modifiers::NONE, Key::Backtick),
            )
        });
        if backtick {
            // トグルに使ったバッククォートが入力欄へ文字として入らないようにする。
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, egui::Event::Text(t) if t == "`"));
            });
        }
        if f1 || backtick {
            self.toggle(ctx);
        }
    }

    /// 1 行を実行する。`SimCommand` はここで適用し、`AppCommand` / 経路問い合わせは結果に載せて返す。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn submit(&mut self, line: &str, world: &mut World, selected: ProvinceId) -> SubmitOutcome {
        self.submit_recording(line, world, selected, None)
    }

    /// [`Console::submit`] と同じ。M4b-2: `recorder` があれば `SimCommand` をリプレイに記録しながら適用する。
    pub fn submit_recording(
        &mut self,
        line: &str,
        world: &mut World,
        selected: ProvinceId,
        recorder: Option<&mut ReplayRecorder>,
    ) -> SubmitOutcome {
        let line = line.trim();
        if line.is_empty() {
            return SubmitOutcome::default();
        }
        if self.history.last().map(String::as_str) != Some(line) {
            self.history.push(line.to_string());
            if self.history.len() > MAX_HISTORY {
                self.history.remove(0);
            }
        }
        self.history_pos = None;
        self.hint = None;
        self.push(LogKind::Input, format!("> {line}"));

        match parse_input(world, line) {
            Err(e) => {
                self.push(LogKind::Error, e.to_string());
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Help) => {
                self.push(LogKind::Help, help_text());
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Clear) => {
                self.log.clear();
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::App(cmd)) => SubmitOutcome {
                app_cmd: Some(cmd),
                ..SubmitOutcome::default()
            },
            Ok(ConsoleInput::Query(Query::Info(prov))) => {
                let target = prov.unwrap_or(selected);
                if prov.is_none() && target.0 == 0 {
                    self.push(
                        LogKind::Error,
                        "プロヴィンスが選択されていません。`info <province_id>` で指定するかマップをクリックしてください",
                    );
                } else {
                    match crate::ui::province_info_lines(world, target) {
                        Some(lines) => self.push(LogKind::Info, lines.join("\n")),
                        None => self.push(LogKind::Error, format!("プロヴィンス {target} は存在しません")),
                    }
                }
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Query(Query::Adj(prov))) => {
                let target = prov.unwrap_or(selected);
                if prov.is_none() && target.0 == 0 {
                    self.push(
                        LogKind::Error,
                        "プロヴィンスが選択されていません。`adj <province_id>` で指定するかマップをクリックしてください",
                    );
                } else {
                    match crate::ui::adjacency_lines(world, target) {
                        Some(lines) => self.push(LogKind::Info, lines.join("\n")),
                        None => self.push(LogKind::Error, format!("プロヴィンス {target} は存在しません")),
                    }
                }
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Query(Query::Path { from, to, same_owner })) => SubmitOutcome {
                path_cmd: Some(PathOverlayCmd::Find { from, to, same_owner }),
                ..SubmitOutcome::default()
            },
            Ok(ConsoleInput::Query(Query::PathClear)) => SubmitOutcome {
                path_cmd: Some(PathOverlayCmd::Clear),
                ..SubmitOutcome::default()
            },
            Ok(ConsoleInput::Query(Query::Hash)) => {
                self.push(
                    LogKind::Info,
                    format!(
                        "data_hash  = {}\nstate_hash = {} (tick {})",
                        gsg_core::format_hash(world.data_hash()),
                        gsg_core::format_hash(world.state_hash()),
                        world.clock().tick
                    ),
                );
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Query(Query::Units(realm))) => {
                self.push(LogKind::Info, unit_lines(world, realm).join("\n"));
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Query(Query::Battles)) => {
                self.push(LogKind::Info, battle_lines(world).join("\n"));
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Query(Query::Realms)) => {
                self.push(LogKind::Info, realm_lines(world).join("\n"));
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Query(Query::Decisions(realm))) => {
                self.push(LogKind::Info, world.scripted_lines(realm).join("\n"));
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Query(Query::Projects(realm))) => {
                self.push(LogKind::Info, world.project_lines(realm).join("\n"));
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Query(Query::Buildings(place))) => {
                self.push(LogKind::Info, world.building_lines(place).join("\n"));
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Query(Query::Eval { realm, expr })) => {
                let bindings = realm.map(gsg_core::script::Bindings::realm).unwrap_or_default();
                match world.eval_expr(&expr, bindings) {
                    Ok(v) => self.push(LogKind::Info, format!("{expr} = {}", world.format_value(v))),
                    Err(e) => self.push(LogKind::Error, e.to_string()),
                }
                SubmitOutcome::default()
            }
            Ok(ConsoleInput::Sim(cmd)) => match match recorder {
                Some(rec) => rec.apply(world, cmd),
                None => world.apply_command(cmd),
            } {
                Ok(result) => {
                    self.push(LogKind::Success, result.message);
                    SubmitOutcome {
                        world_changed: true,
                        territory_changed: true,
                        ..SubmitOutcome::default()
                    }
                }
                Err(e) => {
                    self.push(LogKind::Error, crate::ui::error_chain(&e));
                    SubmitOutcome::default()
                }
            },
        }
    }

    /// Tab 補完。
    pub fn complete(&mut self, world: &World) {
        let candidates = autocomplete_candidates(world, &self.input);
        match candidates.len() {
            0 => self.hint = Some("候補なし".into()),
            1 => {
                self.input = format!("{} ", candidates[0]);
                self.hint = None;
            }
            _ => {
                let prefix = common_prefix(&candidates);
                if prefix.chars().count() > self.input.trim_start().chars().count() {
                    self.input = prefix;
                }
                let shown: Vec<&str> = candidates
                    .iter()
                    .map(|c| c.rsplit(' ').next().unwrap_or(c))
                    .take(24)
                    .collect();
                let more = candidates.len().saturating_sub(shown.len());
                let mut hint = format!("候補: {}", shown.join("  "));
                if more > 0 {
                    hint.push_str(&format!("  …他 {more} 件"));
                }
                self.hint = Some(hint);
            }
        }
        self.cursor_to_end = true;
    }

    /// 履歴移動。`older = true` で 1 つ前へ。
    pub fn navigate_history(&mut self, older: bool) {
        if self.history.is_empty() {
            return;
        }
        let next = match (self.history_pos, older) {
            (None, true) => {
                self.draft = self.input.clone();
                Some(self.history.len() - 1)
            }
            (None, false) => None,
            (Some(p), true) => Some(p.saturating_sub(1)),
            (Some(p), false) if p + 1 < self.history.len() => Some(p + 1),
            (Some(_), false) => None,
        };
        self.history_pos = next;
        self.input = match next {
            Some(p) => self.history[p].clone(),
            None => std::mem::take(&mut self.draft),
        };
        self.cursor_to_end = true;
    }

    /// コンソールウィンドウを描く。コマンドを実行した場合はその結果を返す。
    pub fn show(&mut self, ctx: &egui::Context, world: &mut World, selected: ProvinceId) -> SubmitOutcome {
        let mut outcome = SubmitOutcome::default();
        if !self.open {
            return outcome;
        }
        let input_id = Self::input_id();

        // TextEdit より先にキーを横取りする (フォーカス中のみ)。
        if ctx.memory(|m| m.has_focus(input_id)) {
            let (tab, up, down) = ctx.input_mut(|i| {
                (
                    i.consume_key(Modifiers::NONE, Key::Tab),
                    i.consume_key(Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(Modifiers::NONE, Key::ArrowDown),
                )
            });
            if tab {
                self.complete(world);
            }
            if up {
                self.navigate_history(true);
            }
            if down {
                self.navigate_history(false);
            }
        }

        if self.cursor_to_end {
            if let Some(mut state) = egui::TextEdit::load_state(ctx, input_id) {
                let end = egui::text::CCursor::new(self.input.chars().count());
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                state.store(ctx, input_id);
            }
            self.cursor_to_end = false;
        }

        let mut open = self.open;
        let screen = ctx.content_rect();
        egui::Window::new("コンソール (F1)")
            .id(egui::Id::unique("gsg_console_window"))
            .open(&mut open)
            .default_pos(egui::pos2(
                screen.left() + theme::SCREEN_MARGIN,
                screen.bottom() - 300.0 - 40.0,
            ))
            .default_size([680.0, 300.0])
            .resizable(true)
            .collapsible(false)
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(theme::SURFACE_BG)
                    .stroke(egui::Stroke::new(1.0, theme::BORDER)),
            )
            .show(ctx, |ui| {
                let input_height = ui.text_style_height(&egui::TextStyle::Monospace) + 28.0;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .max_height((ui.available_height() - input_height).max(60.0))
                    .show(ui, |ui| {
                        for line in &self.log {
                            ui.label(RichText::new(&line.text).monospace().color(line.kind.color()));
                        }
                    });
                ui.separator();
                if let Some(hint) = &self.hint {
                    ui.label(RichText::new(hint).small().color(theme::WARNING_TEXT));
                }
                let output = egui::TextEdit::singleline(&mut self.input)
                    .id(input_id)
                    .font(egui::TextStyle::Monospace)
                    .hint_text("コマンドを入力 (help / Tab で補完)")
                    .desired_width(f32::INFINITY)
                    .lock_focus(true)
                    .show(ui);
                let response = &output.response.response;
                if response.changed() {
                    self.hint = None;
                    self.history_pos = None;
                }
                let entered = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if entered {
                    let line = std::mem::take(&mut self.input);
                    outcome = self.submit(&line, world, selected);
                    self.request_focus = true;
                }
                if self.request_focus {
                    response.request_focus();
                    self.request_focus = false;
                }
            });
        if !open {
            self.set_open(ctx, false);
        }
        outcome
    }
}

/// `units [TAG]` の表示行 (ID 昇順)。`realm` 指定時はその Realm が直接所有するユニットのみ。
fn unit_lines(world: &World, realm: Option<RealmId>) -> Vec<String> {
    let tag = |id: RealmId| world.realm(id).map_or_else(|| id.to_string(), |r| r.tag.clone());
    let province = |id: ProvinceId| {
        world
            .province(id)
            .map_or_else(|| id.to_string(), |p| format!("{} ({})", p.name, id))
    };
    let units: Vec<_> = world
        .units()
        .iter()
        .filter(|u| realm.is_none_or(|r| u.owner == r))
        .collect();
    let mut lines = vec![match realm {
        Some(r) => format!("ユニット ({}): {} 体", tag(r), units.len()),
        None => format!("ユニット: {} 体", units.len()),
    }];
    for u in units {
        let moving = match &u.movement {
            Some(mv) => format!(
                " → {} (残り {} / 進捗 {})",
                mv.path.last().map_or_else(String::new, |&p| province(p)),
                mv.path.len(),
                mv.progress
            ),
            None => String::new(),
        };
        lines.push(format!(
            "  #{:<4} {:<5} 兵力 {:>7} {}{}",
            u.id,
            tag(u.owner),
            u.strength,
            province(u.location),
            moving
        ));
    }
    let wars: Vec<String> = world
        .wars()
        .iter()
        .map(|&(a, b)| format!("{}-{}", tag(a), tag(b)))
        .collect();
    if !wars.is_empty() {
        lines.push(format!("戦争中: {}", wars.join(", ")));
    }
    lines
}

/// `realms` の表示行 (`RealmId` 順): 資源・日収・直接支配する陸地・陣営の支配率と、決着の有無。
fn realm_lines(world: &World) -> Vec<String> {
    let tag = |id: RealmId| world.realm(id).map_or_else(|| id.to_string(), |r| r.tag.clone());
    let rules = &world.scenario().rules;
    let resource = &world.scenario().labels.resource;
    let counts = world.controlled_land_counts();
    let mut lines = vec![format!(
        "国: {} (陸プロヴィンス {}、資源 [{}] {})",
        world.realms.len().saturating_sub(1),
        world.land_province_count(),
        resource,
        if world.resources_enabled() { "有効" } else { "無効" }
    )];
    for r in world.realms.iter().filter(|r| r.id.0 != 0) {
        let side = match r.parent {
            None => format!(" 陣営支配率 {}", world.side_land_ratio(r.id)),
            Some(p) => format!(" (宗主 {})", tag(p)),
        };
        lines.push(format!(
            "  {:<5} {} {} {} (日収 {}) 支配 {}{}{}",
            r.tag,
            r.name,
            resource,
            world.stockpile(r.id),
            world.daily_income(r.id),
            counts.get(usize::from(r.id.0)).copied().unwrap_or(0),
            side,
            if world.is_ai(r.id) { " [AI]" } else { "" }
        ));
    }
    match (world.match_outcome(), rules.victory_land_ratio) {
        (Some(m), _) => lines.push(format!(
            "決着: {} ({}、tick {})",
            m.winner.map_or_else(|| "勝者なし".to_string(), tag),
            m.reason.as_str(),
            m.tick
        )),
        (None, Some(ratio)) => lines.push(format!(
            "勝利条件: 支配率 {ratio} 以上{}",
            rules
                .max_days
                .map_or_else(String::new, |d| format!(" / {d} 日で支配率が最も高い陣営"))
        )),
        (None, None) => lines.push("勝敗判定: 無効".to_string()),
    }
    lines
}

/// `battles` の表示行 (`BattleId` 昇順)。
fn battle_lines(world: &World) -> Vec<String> {
    let tag = |id: RealmId| world.realm(id).map_or_else(|| id.to_string(), |r| r.tag.clone());
    let province = |id: ProvinceId| {
        world
            .province(id)
            .map_or_else(|| id.to_string(), |p| format!("{} ({})", p.name, id))
    };
    let side = |ids: &[gsg_core::UnitId]| -> (String, gsg_core::Fixed) {
        let mut total = gsg_core::Fixed::ZERO;
        let list: Vec<String> = ids
            .iter()
            .filter_map(|&id| world.unit(id))
            .map(|u| {
                total += u.strength;
                format!("#{} {} {}", u.id, tag(u.owner), u.strength)
            })
            .collect();
        (list.join(", "), total)
    };
    let battles = world.battles();
    let mut lines = vec![format!("戦闘: {} 件", battles.len())];
    for b in battles {
        let (att, s_att) = side(&b.attackers);
        let (def, s_def) = side(&b.defenders);
        lines.push(format!(
            "  戦闘 {} @ {} (tick {} から {} tick)",
            b.id,
            province(b.province),
            b.start_tick,
            world.clock().tick.saturating_sub(b.start_tick)
        ));
        lines.push(format!("    攻撃側 (計 {s_att}): {att}"));
        lines.push(format!("    防御側 (計 {s_def}): {def}"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn common_prefix_works() {
        assert_eq!(common_prefix(&s(&["set_owner", "set_controller"])), "set_");
        assert_eq!(common_prefix(&s(&["annex"])), "annex");
        assert_eq!(common_prefix(&s(&["abc", "ab"])), "ab");
        assert_eq!(common_prefix(&s(&["東京都", "東北"])), "東");
        assert_eq!(common_prefix(&s(&["x", "y"])), "");
        assert_eq!(common_prefix(&[]), "");
    }

    fn world() -> World {
        let mut w = World::empty([0, 0, 255]);
        w.realms.push(gsg_core::Realm {
            id: gsg_core::RealmId(1),
            tag: "EJP".into(),
            name: "東".into(),
            color: [1, 2, 3],
            parent: None,
        });
        w.tag_to_realm.insert("EJP".into(), gsg_core::RealmId(1));
        w.realms.push(gsg_core::Realm {
            id: gsg_core::RealmId(2),
            tag: "EXX".into(),
            name: "x".into(),
            color: [1, 2, 3],
            parent: None,
        });
        w.tag_to_realm.insert("EXX".into(), gsg_core::RealmId(2));
        w
    }

    #[test]
    fn realms_query_lists_stockpiles_and_victory_state() {
        let mut c = Console::default();
        let mut w = world();
        c.submit("realms", &mut w, ProvinceId(0));
        // push は複数行を 1 行ずつのログに分ける。
        let text = &c.log.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("EJP") && text.contains("EXX"), "{text}");
        assert!(text.contains("物資 0") && text.contains("資源 [物資] 無効"), "{text}");
        assert!(text.contains("勝敗判定: 無効"), "{text}");
        // 資源の仕組みが無効なら recruit はエラーになり、World は変わらない。
        let before = w.state_hash();
        c.submit("recruit EJP 1", &mut w, ProvinceId(0));
        assert_eq!(w.state_hash(), before);
    }

    #[test]
    fn history_navigation() {
        let mut c = Console::default();
        let mut w = world();
        c.submit("help", &mut w, ProvinceId(0));
        c.submit("clear", &mut w, ProvinceId(0));
        c.input = "dra".into();
        c.navigate_history(true);
        assert_eq!(c.input, "clear");
        c.navigate_history(true);
        assert_eq!(c.input, "help");
        c.navigate_history(true);
        assert_eq!(c.input, "help");
        c.navigate_history(false);
        assert_eq!(c.input, "clear");
        c.navigate_history(false);
        assert_eq!(c.input, "dra");
    }

    #[test]
    fn submit_logs_errors_without_panicking() {
        let mut c = Console::default();
        let mut w = world();
        let out = c.submit("no_such_command 1 2", &mut w, ProvinceId(0));
        assert!(!out.world_changed);
        assert_eq!(c.log.last().unwrap().kind, LogKind::Error);
        // `reload` は AppCommand として委譲されるだけで、コンソールは World に触れない。
        let out = c.submit("reload", &mut w, ProvinceId(0));
        assert!(!out.world_changed);
        assert_eq!(out.app_cmd, Some(AppCommand::ReloadData));
        c.submit("clear", &mut w, ProvinceId(0));
        assert!(c.log.is_empty());
    }

    #[test]
    fn tab_completion() {
        let mut c = Console::default();
        let w = world();
        // 複数候補: 共通接頭辞まで補完し、候補一覧をヒントに出す (コマンド名の綴りには依存しない)。
        let set_cmds = autocomplete_candidates(&w, "set");
        assert!(set_cmds.len() >= 2);
        c.input = "set".into();
        c.complete(&w);
        assert_eq!(c.input, common_prefix(&set_cmds));
        let hint = c.hint.clone().unwrap();
        assert!(set_cmds.iter().all(|cmd| hint.contains(cmd.as_str())));
        c.input = "anne".into();
        c.complete(&w);
        assert_eq!(c.input, "annex ");
        c.complete(&w);
        assert_eq!(c.input, "annex E");
        assert!(c.hint.as_deref().unwrap().contains("EJP"));
    }
}
