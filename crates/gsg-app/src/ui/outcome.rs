//! 終局の分類: `World` + `MatchOutcome` + 操作中の陣営 → 見出し・色・1 行説明・結果ラベル (純粋関数)。
//!
//! 終局画面・結果共有カード・決着の通知が同じ分類を使う。コア (`gsg-core`) の `MatchEndReason`
//! (支配率 / 全滅 / 期限) に加えて、**完全制圧** (勝者が陸地の 100% を支配) と **滅亡** (操作中の陣営が
//! すべての領土と部隊を失った) を GUI 側で区別する。これは表示だけの分類で、`World` の `match_outcome`
//! (決着の事実) は変えない。

use std::path::Path;

use eframe::egui::Color32;
use gsg_core::{MatchEndReason, MatchOutcome, RealmId, World};

use super::{format_percent1, loc, theme};

/// 操作中の陣営から見た結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stance {
    Win,
    Loss,
    /// 観戦 (操作する陣営がない)。
    Spectator,
}

/// 結果の種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutcomeKind {
    /// 支配率が勝利条件に達した (陸地の 100% 未満)。
    LandControl,
    /// 勝者が陸地の 100% を支配した。
    TotalConquest,
    /// 他の陣営がすべて脱落した (陸地の 100% 未満)。
    Elimination,
    /// 期限 (`max_days`) に達し、支配率 1 位が勝った。
    TimeLimit,
    /// 操作中の陣営がすべての領土と部隊を失った。
    Eliminated,
    /// 勝者なし。
    NoWinner,
}

/// 見出しの配色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Positive,
    Danger,
    Neutral,
}

impl Tone {
    /// (帯の背景, 文字色)。トークン表の色だけ。
    pub fn colors(self) -> (Color32, Color32) {
        match self {
            Tone::Positive => (theme::POSITIVE, theme::HEADER_FG),
            Tone::Danger => (theme::DANGER_BG, theme::DANGER_FG),
            Tone::Neutral => (theme::HEADER_BG, theme::HEADER_FG),
        }
    }
}

/// 終局画面・共有カードに出す分類結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndReport {
    pub kind: OutcomeKind,
    pub stance: Stance,
    pub tone: Tone,
    /// 見出し (勝利 / 敗北 / 決着 / 完全制圧 / 滅亡 / 判定勝ち / 判定負け / 判定 / 勝者なし)。
    pub headline: String,
    /// 1 行の説明。
    pub subtitle: String,
    /// 経過日数の行に出す文字列 (`完全制圧（312 日）`)。
    pub result_label: String,
    /// 決着までの経過日数。
    pub days: u64,
    /// 勝者の支配率 (勝者なし・滅亡 (勝者不明) は `None`)。
    pub winner_ratio: Option<String>,
}

impl EndReport {
    pub fn colors(&self) -> (Color32, Color32) {
        self.tone.colors()
    }
}

/// 決着時点 (`outcome.tick`) までの経過日数。
pub fn elapsed_days(world: &World, outcome: &MatchOutcome) -> u64 {
    let mut clock = *world.clock();
    clock.tick = outcome.tick;
    clock.total_days()
}

/// 理由の短い説明 (通知・勝者なしの副題)。
pub fn reason_text(reason: MatchEndReason) -> String {
    match reason {
        MatchEndReason::LandControl => loc::t("outcome.reason.land_control", "支配率が勝利条件に達しました"),
        MatchEndReason::Elimination => loc::t("outcome.reason.elimination", "他の陣営がすべて脱落しました"),
        MatchEndReason::TimeLimit => loc::t("outcome.reason.time_limit", "期限に達しました"),
    }
}

/// 全土 (陸プロヴィンスのすべて) の呼び名。日本地図のシナリオは「日本全土」、それ以外は「全土」。
pub fn territory_label(assets_dir: Option<&Path>) -> String {
    let name = assets_dir.and_then(|p| p.file_name()).and_then(|s| s.to_str());
    let in_examples = assets_dir.is_some_and(|p| p.to_string_lossy().contains("examples"));
    match name {
        Some("prototype" | "assets" | "japan_regions") if !in_examples => loc::t("outcome.territory.japan", "日本全土"),
        _ => loc::t("outcome.territory.all", "全土"),
    }
}

/// `side` (の最上位陣営) が陸プロヴィンスのすべてを支配しているか (陸地が 1 つもなければ `false`)。
pub fn holds_all_land(world: &World, side: RealmId) -> bool {
    let total = world.land_province_count();
    let top = world.top_realm(side);
    total > 0
        && world
            .side_land_counts()
            .get(usize::from(top.0))
            .is_some_and(|&n| n == total)
}

/// 陸地の 100% を支配している最上位陣営 (いなければ `None`)。
pub fn total_conqueror(world: &World) -> Option<RealmId> {
    world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0 && r.parent.is_none())
        .map(|r| r.id)
        .find(|&r| holds_all_land(world, r))
}

/// `90.0%` → `90%` (小数が 0 のときは省く)。
fn percent_short(ratio: gsg_core::Fixed) -> String {
    let t = format_percent1(ratio);
    t.strip_suffix(".0%").map_or(t.clone(), |head| format!("{head}%"))
}

/// 起動ランチャーに出す勝利条件 (シナリオの `rules` から。値は書き込まず、ある項目だけ並べる)。
/// 例: `支配率 88% で勝利、900 日で判定` / `支配率 70% で勝利` / `900 日で判定` / `勝敗判定なし`。
pub fn victory_condition(world: &World) -> String {
    let rules = &world.scenario().rules;
    let mut parts = Vec::new();
    if let Some(r) = rules.victory_land_ratio {
        parts.push(loc::tf("outcome.victory.land", "支配率 {pct} で勝利", &[("pct", &percent_short(r))]));
    }
    if let Some(d) = rules.max_days {
        parts.push(loc::tf("outcome.victory.days", "{days} 日で判定", &[("days", &d.to_string())]));
    }
    if parts.is_empty() {
        loc::t("outcome.victory.none", "勝敗判定なし")
    } else {
        parts.join(&loc::t("outcome.victory.sep", "、"))
    }
}

/// アセットのフォルダ名から同梱 3 シナリオを完全一致で判定する (`examples` 配下は `fictional_continent` だけ)。
pub fn bundled_scenario(assets_dir: Option<&Path>) -> Option<super::screens::WebScenario> {
    use super::screens::WebScenario;
    let name = assets_dir.and_then(|p| p.file_name()).and_then(|s| s.to_str());
    let in_examples = assets_dir.is_some_and(|p| p.to_string_lossy().contains("examples"));
    match name {
        Some("fictional_continent") => Some(WebScenario::Fictional),
        Some("japan_regions") if !in_examples => Some(WebScenario::JapanRegions),
        None | Some("prototype" | "assets" | ".") if !in_examples => Some(WebScenario::Simple),
        _ => None,
    }
}

/// シナリオの表示名 (アセットのフォルダから)。結果共有カードと起動ランチャーで同じ名前を使う。
pub fn scenario_name(assets_dir: Option<&Path>) -> String {
    match bundled_scenario(assets_dir) {
        Some(super::screens::WebScenario::Fictional) => loc::t("outcome.scenario.fictional", "架空の大陸"),
        Some(super::screens::WebScenario::JapanRegions) => loc::t("outcome.scenario.regions", "日本 8 地方"),
        Some(super::screens::WebScenario::Simple) => loc::t("outcome.scenario.prototype", "シンプルモード"),
        None => assets_dir
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string(),
    }
}

fn stance_of(world: &World, winner: RealmId, player: Option<RealmId>) -> Stance {
    match player {
        Some(p) if world.same_top_realm(winner, p) => Stance::Win,
        Some(_) => Stance::Loss,
        None => Stance::Spectator,
    }
}

fn plain_headline(stance: Stance) -> (String, Tone) {
    match stance {
        Stance::Win => (loc::t("outcome.headline.win", "勝利"), Tone::Positive),
        Stance::Loss => (loc::t("outcome.headline.loss", "敗北"), Tone::Danger),
        Stance::Spectator => (loc::t("outcome.headline.spectator", "決着"), Tone::Neutral),
    }
}

/// 「{n} 日」の長さ付きラベル (`滅亡（12 日）`)。
fn with_days(key: &str, ja: &str, days: u64) -> String {
    loc::tf(key, ja, &[("days", &days.to_string())])
}

/// 「{name}が{territory}を統一しました」。
fn unified(name: &str, territory: &str) -> String {
    loc::tf("outcome.sub.unified", "{name}が{territory}を統一しました", &[("name", name), ("territory", territory)])
}

/// 終局の分類。`outcome == None` は「決着前に操作中の陣営が脱落した」画面 (`滅亡`)。
///
/// 勝者の支配率・陸地の 100% は **現在の** `World` から求める (終局画面は決着の日のまま止まっているので
/// 決着時点と同じ)。`territory` は全土の呼び名 ([`territory_label`])。
pub fn classify(world: &World, outcome: Option<&MatchOutcome>, player: Option<RealmId>, territory: &str) -> EndReport {
    let Some(o) = outcome else {
        let days = world.clock().total_days();
        let subtitle = match player.and_then(|p| world.realm(world.top_realm(p))) {
            Some(r) => loc::tf("outcome.sub.eliminated_named", "{name} — すべての領土と部隊を失いました", &[("name", &loc::realm_name_of(r))]),
            None => loc::t("outcome.sub.eliminated", "すべての領土と部隊を失いました"),
        };
        return EndReport {
            kind: OutcomeKind::Eliminated,
            stance: Stance::Loss,
            tone: Tone::Danger,
            headline: loc::t("outcome.headline.eliminated", "滅亡"),
            subtitle,
            result_label: with_days("outcome.result.eliminated", "滅亡（{days} 日）", days),
            days,
            winner_ratio: None,
        };
    };
    let days = elapsed_days(world, o);
    let Some(winner) = o.winner else {
        return EndReport {
            kind: OutcomeKind::NoWinner,
            stance: player.map_or(Stance::Spectator, |_| Stance::Loss),
            tone: Tone::Neutral,
            headline: loc::t("outcome.headline.no_winner", "勝者なし"),
            subtitle: loc::tf("outcome.sub.no_winner", "{reason} — 勝者なし", &[("reason", &reason_text(o.reason))]),
            result_label: with_days("outcome.result.no_winner", "勝者なし（{days} 日）", days),
            days,
            winner_ratio: None,
        };
    };
    let top = world.top_realm(winner);
    let stance = stance_of(world, winner, player);
    let name = world.realm(top).map_or_else(|| loc::t("outcome.winner_default", "勝者"), loc::realm_name_of);
    let ratio = world.side_land_ratio(top);
    let ratio_text = format_percent1(ratio);
    let winner_ratio = Some(ratio_text.clone());
    let total = holds_all_land(world, top);

    // 操作中の陣営が脱落した (勝者が別にいる)。
    if stance == Stance::Loss && player.is_some_and(|p| world.is_realm_eliminated(p)) {
        let subtitle = if total {
            unified(&name, territory)
        } else {
            loc::t("outcome.sub.eliminated", "すべての領土と部隊を失いました")
        };
        return EndReport {
            kind: OutcomeKind::Eliminated,
            stance,
            tone: Tone::Danger,
            headline: loc::t("outcome.headline.eliminated", "滅亡"),
            subtitle,
            result_label: with_days("outcome.result.eliminated", "滅亡（{days} 日）", days),
            days,
            winner_ratio,
        };
    }

    let report = |kind, tone, headline: String, subtitle: String, result_label: String| EndReport {
        kind,
        stance,
        tone,
        headline,
        subtitle,
        result_label,
        days,
        winner_ratio: winner_ratio.clone(),
    };

    if total {
        return match stance {
            Stance::Win => report(
                OutcomeKind::TotalConquest,
                Tone::Positive,
                loc::t("outcome.headline.total_conquest", "完全制圧"),
                loc::tf("outcome.sub.unified_self", "{territory}を統一しました", &[("territory", territory)]),
                with_days("outcome.result.total_conquest", "完全制圧（{days} 日）", days),
            ),
            Stance::Loss => report(
                OutcomeKind::TotalConquest,
                Tone::Danger,
                loc::t("outcome.headline.loss", "敗北"),
                unified(&name, territory),
                with_days("outcome.result.total_conquest", "完全制圧（{days} 日）", days),
            ),
            Stance::Spectator => report(
                OutcomeKind::TotalConquest,
                Tone::Neutral,
                loc::t("outcome.headline.total_conquest", "完全制圧"),
                unified(&name, territory),
                with_days("outcome.result.total_conquest", "完全制圧（{days} 日）", days),
            ),
        };
    }

    match o.reason {
        MatchEndReason::LandControl => {
            let (headline, tone) = plain_headline(stance);
            let win = stance == Stance::Win;
            let subtitle = match world.scenario().rules.victory_land_ratio {
                Some(r) => {
                    let pct = percent_short(r);
                    let args = [("pct", pct.as_str()), ("ratio", ratio_text.as_str()), ("name", name.as_str())];
                    if win {
                        loc::tf("outcome.sub.land_held", "国土の {pct} を支配しました（{ratio}）", &args)
                    } else {
                        loc::tf("outcome.sub.land_held_other", "{name}が国土の {pct} を支配しました（{ratio}）", &args)
                    }
                }
                None => {
                    let args = [("ratio", ratio_text.as_str()), ("name", name.as_str())];
                    if win {
                        loc::tf("outcome.sub.land_reached", "支配率が勝利条件に達しました（{ratio}）", &args)
                    } else {
                        loc::tf("outcome.sub.land_reached_other", "{name}が勝利条件に達しました（{ratio}）", &args)
                    }
                }
            };
            let result = loc::tf(
                "outcome.result.land",
                "支配率{headline}（{days} 日）",
                &[("headline", headline.as_str()), ("days", &days.to_string())],
            );
            report(OutcomeKind::LandControl, tone, headline, subtitle, result)
        }
        MatchEndReason::Elimination => {
            let (headline, tone) = plain_headline(stance);
            let subtitle = match stance {
                Stance::Win => loc::t("outcome.reason.elimination", "他の陣営がすべて脱落しました"),
                _ => loc::tf("outcome.sub.all_but", "{name}以外の陣営がすべて脱落しました", &[("name", &name)]),
            };
            let result = with_days("outcome.result.elimination", "最後の生き残り（{days} 日）", days);
            report(OutcomeKind::Elimination, tone, headline, subtitle, result)
        }
        MatchEndReason::TimeLimit => {
            let (headline, tone) = match stance {
                Stance::Win => (loc::t("outcome.headline.decision_win", "判定勝ち"), Tone::Positive),
                Stance::Loss => (loc::t("outcome.headline.decision_loss", "判定負け"), Tone::Danger),
                Stance::Spectator => (loc::t("outcome.headline.decision", "判定"), Tone::Neutral),
            };
            let limit = world
                .scenario()
                .rules
                .max_days
                .map_or_else(
                    || loc::t("outcome.limit.plain", "期限"),
                    |d| loc::tf("outcome.limit.days", "期限（{days} 日）", &[("days", &d.to_string())]),
                );
            let args = [("limit", limit.as_str()), ("name", name.as_str()), ("ratio", ratio_text.as_str())];
            let subtitle = match stance {
                Stance::Win => loc::tf("outcome.sub.time_win", "{limit}に達し、支配率 1 位（{ratio}）で勝利", &args),
                _ => loc::tf("outcome.sub.time_other", "{limit}に達し、{name}が支配率 1 位（{ratio}）で勝利", &args),
            };
            let top_label = if stance == Stance::Win {
                loc::t("outcome.top.control", "支配率")
            } else {
                loc::t("outcome.top.leader", "首位")
            };
            let result = loc::tf(
                "outcome.result.time_limit",
                "{headline}（{days} 日・{top} {ratio}）",
                &[("headline", headline.as_str()), ("days", &days.to_string()), ("top", top_label.as_str()), ("ratio", ratio_text.as_str())],
            );
            report(OutcomeKind::TimeLimit, tone, headline, subtitle, result)
        }
    }
}

/// 決着の通知文 (HUD のトースト・コンソール共通)。`realm` は陣営名の表示関数。
pub fn match_end_note(
    world: &World,
    winner: Option<RealmId>,
    reason: MatchEndReason,
    realm: impl Fn(RealmId) -> String,
) -> String {
    match winner {
        Some(w) if holds_all_land(world, w) => {
            loc::tf("outcome.note.total", "全土を統一しました。{realm}の完全制圧で決着しました", &[("realm", &realm(w))])
        }
        Some(w) => loc::tf("outcome.note.win", "{reason}。{realm}の勝利で決着しました", &[("reason", &reason_text(reason)), ("realm", &realm(w))]),
        None => loc::tf("outcome.note.no_winner", "{reason}。勝者なしで決着しました", &[("reason", &reason_text(reason))]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gsg_core::{Fixed, Province, ProvinceId, ProvinceKind, Realm, Scenario, State, StateId};

    const A: RealmId = RealmId(1);
    const B: RealmId = RealmId(2);
    const C: RealmId = RealmId(3);

    /// 陸 4 つ (A=2, B=1, C=1) と 1 つの海。支配率は A 50%, B 25%, C 25%。
    fn world() -> World {
        let mut w = World::empty([1, 2, 3]);
        for (id, tag, name) in [(1u16, "AAA", "甲"), (2, "BBB", "乙"), (3, "CCC", "丙")] {
            w.realms.push(Realm { id: RealmId(id), tag: tag.into(), name: name.into(), color: [id as u8, 0, 0], parent: None });
        }
        for (i, owner) in [A, A, B, C].into_iter().enumerate() {
            let id = i as u16 + 1;
            w.states.push(State {
                id: StateId(id),
                name: format!("S{id}"),
                owner,
                color: [1, 1, 1],
                provinces: vec![ProvinceId(id)],
            });
            w.provinces.push(Province {
                id: ProvinceId(id),
                name: format!("P{id}"),
                rgb: [id as u8, 0, 0],
                kind: ProvinceKind::Land,
                state_id: Some(StateId(id)),
                controller: Some(owner),
            });
        }
        w.provinces.push(Province {
            id: ProvinceId(5),
            name: "海".into(),
            rgb: [9, 9, 9],
            kind: ProvinceKind::Sea,
            state_id: None,
            controller: None,
        });
        let mut s = Scenario::default();
        s.rules.victory_land_ratio = Some(Fixed::from_milli(500));
        s.rules.max_days = Some(900);
        w.scenario = s;
        w
    }

    fn out(winner: Option<RealmId>, reason: MatchEndReason, tick: u64) -> MatchOutcome {
        MatchOutcome { winner, reason, tick }
    }

    fn conquer_all(w: &mut World, who: RealmId) {
        for p in w.provinces.iter_mut().filter(|p| p.kind == ProvinceKind::Land) {
            p.controller = Some(who);
        }
    }

    #[test]
    fn land_control_below_100_percent_reports_the_rule_and_the_actual_ratio() {
        let w = world();
        let o = out(Some(A), MatchEndReason::LandControl, 24 * 245);
        let win = classify(&w, Some(&o), Some(A), "日本全土");
        assert_eq!((win.kind, win.headline.as_str(), win.tone), (OutcomeKind::LandControl, "勝利", Tone::Positive));
        assert_eq!(win.subtitle, "国土の 50% を支配しました（50.0%）");
        assert_eq!(win.result_label, "支配率勝利（245 日）");
        assert_eq!(win.days, 245);

        let lose = classify(&w, Some(&o), Some(B), "日本全土");
        assert_eq!((lose.headline.as_str(), lose.tone, lose.stance), ("敗北", Tone::Danger, Stance::Loss));
        assert_eq!(lose.subtitle, "甲が国土の 50% を支配しました（50.0%）");
        assert_eq!(lose.result_label, "支配率敗北（245 日）");

        let spec = classify(&w, Some(&o), None, "日本全土");
        assert_eq!((spec.headline.as_str(), spec.tone), ("決着", Tone::Neutral));
        assert_eq!(spec.result_label, "支配率決着（245 日）");
    }

    #[test]
    fn victory_condition_is_read_from_the_scenario_rules() {
        let mut w = world();
        assert_eq!(victory_condition(&w), "支配率 50% で勝利、900 日で判定");
        w.scenario.rules.victory_land_ratio = Some(Fixed::from_milli(880));
        w.scenario.rules.max_days = Some(720);
        assert_eq!(victory_condition(&w), "支配率 88% で勝利、720 日で判定");
        w.scenario.rules.victory_land_ratio = Some(Fixed::from_milli(375));
        w.scenario.rules.max_days = None;
        assert_eq!(victory_condition(&w), "支配率 37.5% で勝利");
        w.scenario.rules.victory_land_ratio = None;
        w.scenario.rules.max_days = Some(100);
        assert_eq!(victory_condition(&w), "100 日で判定");
        w.scenario.rules.max_days = None;
        assert_eq!(victory_condition(&w), "勝敗判定なし");
    }

    #[test]
    fn scenario_name_follows_the_asset_folder() {
        use super::super::screens::WebScenario;
        use std::path::Path;
        assert_eq!(scenario_name(None), "シンプルモード");
        assert_eq!(scenario_name(Some(Path::new("assets/prototype"))), "シンプルモード");
        assert_eq!(scenario_name(Some(Path::new("assets/japan_regions"))), "日本 8 地方");
        assert_eq!(scenario_name(Some(Path::new("assets/examples/fictional_continent"))), "架空の大陸");
        assert_eq!(scenario_name(Some(Path::new("mods/my_world"))), "my_world");
        assert_eq!(bundled_scenario(Some(Path::new("mods/japan_regions_backup"))), None);
        assert_eq!(scenario_name(Some(Path::new("mods/japan_regions_backup"))), "japan_regions_backup");
        assert_eq!(bundled_scenario(Some(Path::new("assets/japan_regions"))), Some(WebScenario::JapanRegions));
        assert_eq!(bundled_scenario(Some(Path::new("assets/examples/japan_regions"))), None);
        assert_eq!(bundled_scenario(Some(Path::new("assets/examples/prototype"))), None);
        assert_eq!(bundled_scenario(Some(Path::new("assets/examples/fictional_continent"))), Some(WebScenario::Fictional));
    }

    #[test]
    fn rule_value_keeps_its_decimal_when_it_is_not_a_whole_percent() {
        let mut w = world();
        w.scenario.rules.victory_land_ratio = Some(Fixed::from_milli(375));
        let o = out(Some(A), MatchEndReason::LandControl, 24);
        assert!(classify(&w, Some(&o), Some(A), "").subtitle.starts_with("国土の 37.5% を"), "{:?}", classify(&w, Some(&o), Some(A), ""));
    }

    #[test]
    fn holding_every_land_province_is_a_total_conquest_for_any_reason() {
        let mut w = world();
        conquer_all(&mut w, A);
        assert!(holds_all_land(&w, A) && !holds_all_land(&w, B));
        assert_eq!(total_conqueror(&w), Some(A));
        for reason in [MatchEndReason::LandControl, MatchEndReason::Elimination, MatchEndReason::TimeLimit] {
            let o = out(Some(A), reason, 24 * 312);
            let win = classify(&w, Some(&o), Some(A), "日本全土");
            assert_eq!((win.kind, win.headline.as_str(), win.tone), (OutcomeKind::TotalConquest, "完全制圧", Tone::Positive), "{reason:?}");
            assert_eq!(win.subtitle, "日本全土を統一しました");
            assert_eq!(win.result_label, "完全制圧（312 日）");
        }
        let o = out(Some(A), MatchEndReason::LandControl, 24 * 312);
        // 観戦 / 他の地名のシナリオ。
        let spec = classify(&w, Some(&o), None, "全土");
        assert_eq!((spec.headline.as_str(), spec.tone), ("完全制圧", Tone::Neutral));
        assert_eq!(spec.subtitle, "甲が全土を統一しました");
        // 負けた側は領土を失い部隊も無ければ滅亡。部隊が残っていれば敗北のまま。
        let dead = classify(&w, Some(&o), Some(B), "日本全土");
        assert_eq!((dead.kind, dead.headline.as_str()), (OutcomeKind::Eliminated, "滅亡"), "{dead:?}");
        assert_eq!(dead.subtitle, "甲が日本全土を統一しました");
        assert_eq!(dead.result_label, "滅亡（312 日）");
    }

    #[test]
    fn elimination_is_not_total_conquest_while_neutral_land_remains() {
        let mut w = world();
        // B と C の領土を無所属にする (A の支配は 2/4 のまま)。ユニットも無いので B, C は脱落。
        for p in w.provinces.iter_mut().filter(|p| p.id.0 >= 3 && p.kind == ProvinceKind::Land) {
            p.controller = None;
        }
        let o = out(Some(A), MatchEndReason::Elimination, 24 * 40);
        let win = classify(&w, Some(&o), Some(A), "日本全土");
        assert_eq!((win.kind, win.headline.as_str()), (OutcomeKind::Elimination, "勝利"));
        assert_eq!(win.subtitle, "他の陣営がすべて脱落しました");
        assert_eq!(win.result_label, "最後の生き残り（40 日）");
        let spec = classify(&w, Some(&o), None, "日本全土");
        assert_eq!((spec.headline.as_str(), spec.subtitle.as_str()), ("決着", "甲以外の陣営がすべて脱落しました"));
        // 脱落した操作陣営は 滅亡。
        let dead = classify(&w, Some(&o), Some(C), "日本全土");
        assert_eq!((dead.kind, dead.headline.as_str()), (OutcomeKind::Eliminated, "滅亡"));
        assert_eq!(dead.subtitle, "すべての領土と部隊を失いました");

        // 全土を支配していれば Elimination でも 完全制圧。
        conquer_all(&mut w, A);
        assert_eq!(classify(&w, Some(&o), Some(A), "日本全土").headline, "完全制圧");
    }

    #[test]
    fn time_limit_is_a_judged_result_with_the_top_ratio() {
        let w = world();
        let o = out(Some(A), MatchEndReason::TimeLimit, 24 * 900);
        let win = classify(&w, Some(&o), Some(A), "日本全土");
        assert_eq!((win.kind, win.headline.as_str(), win.tone), (OutcomeKind::TimeLimit, "判定勝ち", Tone::Positive));
        assert_eq!(win.subtitle, "期限（900 日）に達し、支配率 1 位（50.0%）で勝利");
        assert_eq!(win.result_label, "判定勝ち（900 日・支配率 50.0%）");

        let lose = classify(&w, Some(&o), Some(B), "日本全土");
        assert_eq!((lose.headline.as_str(), lose.tone), ("判定負け", Tone::Danger));
        assert_eq!(lose.subtitle, "期限（900 日）に達し、甲が支配率 1 位（50.0%）で勝利");
        assert_eq!(lose.result_label, "判定負け（900 日・首位 50.0%）");

        let spec = classify(&w, Some(&o), None, "日本全土");
        assert_eq!((spec.headline.as_str(), spec.tone), ("判定", Tone::Neutral));
        assert_eq!(spec.result_label, "判定（900 日・首位 50.0%）");

        let mut w = w;
        w.scenario.rules.max_days = None;
        assert!(classify(&w, Some(&o), Some(A), "").subtitle.starts_with("期限に達し、"));
    }

    #[test]
    fn eliminated_player_without_a_decision_reads_as_destroyed() {
        let mut w = world();
        for p in w.provinces.iter_mut().filter(|p| p.id.0 == 4) {
            p.controller = None;
        }
        let r = classify(&w, None, Some(C), "日本全土");
        assert_eq!((r.kind, r.headline.as_str(), r.tone, r.stance), (OutcomeKind::Eliminated, "滅亡", Tone::Danger, Stance::Loss));
        assert_eq!(r.subtitle, "丙 — すべての領土と部隊を失いました");
        assert_eq!(r.result_label, "滅亡（0 日）");
        let r = classify(&w, None, None, "日本全土");
        assert_eq!(r.subtitle, "すべての領土と部隊を失いました");
    }

    #[test]
    fn no_winner_keeps_the_reason_and_a_neutral_tone() {
        let w = world();
        let r = classify(&w, Some(&out(None, MatchEndReason::TimeLimit, 24 * 900)), Some(A), "日本全土");
        assert_eq!((r.kind, r.headline.as_str(), r.tone), (OutcomeKind::NoWinner, "勝者なし", Tone::Neutral));
        assert_eq!(r.result_label, "勝者なし（900 日）");
    }

    #[test]
    fn territory_label_names_japan_only_for_the_japan_scenarios() {
        assert_eq!(territory_label(Some(Path::new("assets/prototype"))), "日本全土");
        assert_eq!(territory_label(Some(Path::new("assets/japan_regions"))), "日本全土");
        assert_eq!(territory_label(Some(Path::new("assets"))), "日本全土");
        assert_eq!(territory_label(Some(Path::new("assets/examples/fictional_continent"))), "全土");
        assert_eq!(territory_label(Some(Path::new("assets/examples/prototype"))), "全土");
        assert_eq!(territory_label(Some(Path::new("mods/other"))), "全土");
        assert_eq!(territory_label(None), "全土");
    }

    #[test]
    fn match_end_note_names_total_conquest() {
        let mut w = world();
        let name = |r: RealmId| w_name(r);
        fn w_name(r: RealmId) -> String {
            format!("R{}", r.0)
        }
        assert_eq!(match_end_note(&w, Some(A), MatchEndReason::TimeLimit, name), "期限に達しました。R1の勝利で決着しました");
        conquer_all(&mut w, A);
        assert_eq!(match_end_note(&w, Some(A), MatchEndReason::LandControl, name), "全土を統一しました。R1の完全制圧で決着しました");
        assert!(match_end_note(&w, None, MatchEndReason::Elimination, name).ends_with("勝者なしで決着しました"));
    }
}
