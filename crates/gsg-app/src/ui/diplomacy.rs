//! M6 Step 3: 外交の画面 (防衛同盟・包囲網・宣戦予告・AI からの同盟の提案カード)。
//!
//! 画面 1 行ルール:
//! - 同盟: 「同盟国が宣戦されたら、自動で参戦します（停戦中でも守りに入ります）」
//! - 包囲網: 「陸地の 30% 以上を持つ大国には包囲網を作れます。仲間が戦えば一斉に参戦します」
//!
//! - **外交パネル** ([`paint_coalition_section`] / [`paint_realm_ties_line`] / [`paint_alliance_row`]): 講和の行と同じ
//!   ボタンの作法 (白地・黒枠・右端 `›`、2 行目に受諾の見込み) で、同盟の提案・破棄・包囲網の参加 / 離脱を 1 タップで出す。
//!   見込みも理由もコアの [`gsg_core::alliance_acceptance`] の結果をそのまま訳したもの (ホバー・長押し不要で常に見える)。
//! - **提案カード** ([`proposal_card`]): AI からの同盟の提案を 1 タップで受諾 / 拒否する非モーダルのカード
//!   (講和のカードと位置・大きさを共有し、講和のカードが先に出ているあいだは出さない)。
//! - **確認文面** ([`declare_war_confirm_body`] / [`break_alliance_confirm_body`]): 宣戦の確認に自動参戦の予告を足す。
//!
//! すべて `World::diplomacy_rules()` が `Some` のシナリオだけで描く (無ければ既存の画面のまま)。
//! 表示だけの状態で `World` にもセーブにも入らない。

use std::collections::BTreeSet;

use eframe::egui::{self, Pos2, Rect, Vec2};
use gsg_core::{
    AllianceFactors, AllianceReason, AllianceVerdict, Fixed, RealmId, WarCallKind, WarCallerPreview, World,
};

use super::breakdown::{num, signed};
use super::hud::InspectorAction;
use super::icons::{self, Icon as Picto};
use super::inspect::{CardView, InspectPage, Line, RowView, Tone};
use super::peace::{self, INSPECT_STRIP_W, MARK_NG, MARK_OK};
use super::theme;
use super::widgets::{self, CellLook, Glyph, HoiTooltip, TouchKind};
use super::{format_percent1, gfx, loc, realm_color, realm_display, UiMode};

pub fn proposal_card_id() -> egui::Id {
    egui::Id::unique("gsg_alliance_card")
}

// ---------------------------------------------------------------------------
// 文言
// ---------------------------------------------------------------------------

/// 理由コードの 1 行 (文言の表 `alliance.reason.<code>` があればそれ、無ければコアの既定)。
pub fn reason_text(reason: AllianceReason) -> String {
    loc::t(&format!("alliance.reason.{}", reason.code()), reason.text_ja())
}

/// 同盟を提案できるようになるまでの残り日数 (待ち期間中だけ)。
pub fn cooldown_days_left(world: &World, a: RealmId, b: RealmId) -> Option<u64> {
    world.alliance_cooldown_until(a, b).map(|d| d.saturating_sub(world.clock().day_index()))
}

/// 画面 1 行ルール (同盟)。
pub fn alliance_one_line_rule() -> String {
    loc::t("alliance.one_line_rule", "同盟国が宣戦されたら、自動で参戦します（停戦中でも守りに入ります）")
}

/// 提案カード (幅 352 px) に収まる短い 1 行。「停戦中でも守りに入る」は受諾ボタンのツールチップへ回す。
pub fn alliance_card_rule() -> String {
    loc::t("alliance.card.rule", "同盟国が宣戦されたら自動で参戦します")
}

/// `30.0%` → `30%` (整数のしきい値はすっきり出す)。
fn threshold_text(v: Fixed) -> String {
    format_percent1(v).replace(".0%", "%")
}

/// 画面 1 行ルール (包囲網。しきい値はシナリオの `coalition_threshold`)。
pub fn coalition_one_line_rule(world: &World) -> String {
    let pct = world.diplomacy_rules().map_or_else(String::new, |r| threshold_text(r.coalition_threshold));
    loc::tf("coalition.one_line_rule", "陸地の {pct} 以上を持つ大国には包囲網を作れます。仲間が戦えば一斉に参戦します", &[("pct", &pct)])
}

/// 計算済みの受諾見込み (内訳を出せる理由) か。8 種の不適格理由と、プレイヤーの判断・期限切れ・無効化は `false`。
pub fn is_inspectable_verdict(v: &AllianceVerdict) -> bool {
    matches!(
        v.reason,
        AllianceReason::SharedEnemy
            | AllianceReason::CommonThreat
            | AllianceReason::Neighbor
            | AllianceReason::Willing
            | AllianceReason::StrongPower
            | AllianceReason::BorderRivalry
            | AllianceReason::HasAllies
            | AllianceReason::NotInterested
    )
}

/// 包囲網に加われない理由の 1 行 (`rr` / `rt` は呼び出し側で計算済みの支配率)。
fn coalition_ineligible_reason_for(world: &World, target: RealmId, rr: Fixed, rt: Fixed) -> String {
    let Some(rules) = world.diplomacy_rules() else {
        return loc::t("coalition.ineligible.generic", "この陣営への包囲網には参加できません");
    };
    let threshold = rules.coalition_threshold;
    if rt < threshold {
        loc::tf(
            "coalition.ineligible.target_small",
            "{target}の支配率（{rt}）が {threshold} 未満のため参加できません",
            &[
                ("target", &realm_display(world, world.top_realm(target), UiMode::Player)),
                ("rt", &format_percent1(rt)),
                ("threshold", &format_percent1(threshold)),
            ],
        )
    } else if rr >= threshold {
        loc::tf(
            "coalition.ineligible.self_big",
            "自陣営の支配率（{rr}）が {threshold} 以上のため参加できません",
            &[("rr", &format_percent1(rr)), ("threshold", &format_percent1(threshold))],
        )
    } else if rr >= rt {
        loc::tf(
            "coalition.ineligible.not_smaller",
            "自陣営の支配率（{rr}）が相手以上のため参加できません",
            &[("rr", &format_percent1(rr))],
        )
    } else {
        loc::t("coalition.ineligible.generic", "この陣営への包囲網には参加できません")
    }
}

/// 包囲網に加われない理由の 1 行。コアの理由文字列はパースせず、`cmd_join_coalition` と同じ順序で `world` から
/// 再計算して文言の表へ写す (`CommandError::CoalitionIneligible` と外交パネルが共有する)。
pub fn coalition_ineligible_reason(world: &World, realm: RealmId, target: RealmId) -> String {
    coalition_ineligible_reason_for(
        world,
        target,
        world.side_land_ratio(realm),
        world.side_land_ratio(target),
    )
}

/// 外交パネルの右端タグ「同盟中」の詳細 (タップ・長押しで固定)。
pub fn allied_tip(name: &str) -> HoiTooltip {
    HoiTooltip::new(loc::tf("hud.dip.allied_title", "{name}と同盟中", &[("name", name)]))
        .icon(Picto::Shield, theme::ACCENT)
        .line(alliance_one_line_rule())
        .note(loc::t("hud.dip.allied_note", "同盟国の領土は、通行や補充に使えます"))
}

/// 見込みの行 (`相手は受けそう（共通の敵がいる）` / `相手は受けない（国境で対立している）`)。
pub fn outlook_sentence(ok: bool, reason: &str) -> String {
    if ok {
        loc::tf("alliance.sentence.ok", "相手は受けそう（{reason}）", &[("reason", reason)])
    } else {
        loc::tf("alliance.sentence.ng", "相手は受けない（{reason}）", &[("reason", reason)])
    }
}

// ---------------------------------------------------------------------------
// 描画の小さな部品
// ---------------------------------------------------------------------------

/// 右端 `›` つきの全幅の操作ボタン (白地・黒枠。高さ `MIN_TOUCH`)。タップされたら `true`。
fn action_row(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, label: &str, fg: egui::Color32, tip: HoiTooltip) -> bool {
    let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::MIN_TOUCH));
    let t = widgets::touch(ui, row, salt, tip, TouchKind::Action);
    let look = widgets::cell_look(false, false, t.hovered);
    widgets::paint_cell(ui.painter(), row, CellLook { fg, ..look });
    let painter = ui.painter();
    let edge = row.right() - theme::SPACE_SM;
    widgets::paint_chevron_right(painter, row, edge, fg);
    let x0 = row.left() + theme::SPACE_SM;
    let g = widgets::layout_truncated(painter, label, &theme::body(), fg, (edge - widgets::CHEVRON_SLOT - x0).max(1.0));
    painter.galley(widgets::snap_pos(Pos2::new(x0, row.center().y - g.size().y * 0.5)), g, fg);
    t.fired
}

/// 静かな 1 行の注記 (高さ `h`)。`fill` があれば塗る。長いときは `…` で省き、全文はタップ・長押しの詳細に出す。
#[allow(clippy::too_many_arguments)]
fn note_row(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    h: f32,
    fill: Option<egui::Color32>,
    left: f32,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    tip: HoiTooltip,
) {
    let row = widgets::snap_rect(widgets::full_width_rect(ui, h));
    widgets::touch(ui, row, salt, tip, TouchKind::Reference);
    let painter = ui.painter();
    if let Some(f) = fill {
        painter.rect_filled(row, egui::CornerRadius::ZERO, f);
    }
    let x0 = row.left() + left;
    let g = widgets::layout_truncated(painter, text, &font, color, (row.right() - theme::SPACE_SM - x0).max(1.0));
    painter.galley(widgets::snap_pos(Pos2::new(x0, row.center().y - g.size().y * 0.5)), g, color);
}

/// 全文だけを見せる簡単な詳細。
fn text_tip(title: &str, text: &str) -> HoiTooltip {
    HoiTooltip::new(title.to_string()).line(text.to_string())
}

// ---------------------------------------------------------------------------
// 包囲網セクション
// ---------------------------------------------------------------------------

/// 外交パネルの最上部の包囲網のセクション。標的 (しきい値以上の大国と、すでに包囲網がある陣営) ごとに
/// 「標的と支配率」「加盟国」「自陣営の操作 (参加・離脱・参加できない理由)」の 2〜3 行。標的が無ければ何も描かない。
pub fn paint_coalition_section(
    ui: &mut egui::Ui,
    world: &World,
    snap: &gsg_core::DiplomacySnapshot,
    player: Option<RealmId>,
    mode: UiMode,
    actions: &mut Vec<InspectorAction>,
) {
    let Some(rules) = world.diplomacy_rules() else {
        return;
    };
    let threshold = rules.coalition_threshold;
    let mut targets: BTreeSet<RealmId> = world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0 && r.parent.is_none() && !snap.is_realm_eliminated(r.id) && snap.side_land_ratio(r.id) >= threshold)
        .map(|r| r.id)
        .collect();
    targets.extend(world.coalitions().keys().copied());
    targets.retain(|&t| !snap.is_realm_eliminated(t));
    if targets.is_empty() {
        return;
    }
    let atlas = icons::atlas(ui.ctx());
    let gfx = gfx::current(ui.ctx());
    let rule = coalition_one_line_rule(world);
    let sep = loc::t("diplomacy.list_sep", "・");

    // 見出し帯 (SURFACE_SUNK。左端に縦バーは付けない)。
    let head = widgets::snap_rect(widgets::full_width_rect(ui, theme::STRIP_H));
    widgets::touch(
        ui,
        head,
        "coal_head",
        HoiTooltip::new(loc::t("coalition.title_tip", "包囲網")).icon(Picto::Shield, theme::TEXT_PRIMARY).line(rule.clone()),
        TouchKind::Reference,
    );
    {
        let painter = ui.painter();
        painter.rect_filled(head, egui::CornerRadius::ZERO, theme::SURFACE_SUNK);
        let ic = Rect::from_center_size(Pos2::new(head.left() + theme::SPACE_SM + 8.0, head.center().y), Vec2::splat(16.0));
        icons::paint_icon(painter, &atlas, Picto::Shield, ic, theme::TEXT_PRIMARY);
        let title = loc::tf("coalition.title", "包囲網（支配率 {pct} 以上）", &[("pct", &threshold_text(threshold))]);
        let x = ic.right() + theme::SPACE_SM;
        let g = widgets::layout_truncated(painter, &title, &theme::body(), theme::TEXT_PRIMARY, (head.right() - theme::SPACE_SM - x).max(1.0));
        painter.galley(widgets::snap_pos(Pos2::new(x, head.center().y - g.size().y * 0.5)), g, theme::TEXT_PRIMARY);
        widgets::paint_row_divider(painter, head);
    }

    let me = player.filter(|&p| !snap.is_realm_eliminated(p));
    for &t in &targets {
        let name = realm_display(world, t, mode);
        let ratio = format_percent1(snap.side_land_ratio(t));
        // 1 行目: 旗 + 標的 + 支配率。
        let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::STRIP_H));
        {
            let painter = ui.painter();
            let flag_r = Rect::from_center_size(Pos2::new(row.left() + 20.0, row.center().y), Vec2::new(24.0, 16.0));
            let tag = world.realm(t).map(|r| r.tag.clone()).unwrap_or_default();
            widgets::paint_realm_flag_tex(painter, flag_r, realm_color(world, t), t.0, gfx.flag(&tag));
            let ratio_w = widgets::text_width(painter, &ratio, &theme::mono_small());
            widgets::paint_text_right(painter, row, row.right() - theme::SPACE_SM, &ratio, &theme::mono_small(), theme::DANGER);
            let x = flag_r.right() + theme::SPACE_SM;
            let g = widgets::layout_truncated(painter, &name, &theme::body(), theme::TEXT_PRIMARY, (row.right() - theme::SPACE_MD - ratio_w - x).max(1.0));
            painter.galley(widgets::snap_pos(Pos2::new(x, row.center().y - g.size().y * 0.5)), g, theme::TEXT_PRIMARY);
        }
        // 2 行目: 加盟国。
        let members: Vec<RealmId> = world.coalitions().get(&t).map(|m| m.iter().copied().collect()).unwrap_or_default();
        let names: Vec<String> = members.iter().map(|&m| realm_display(world, m, mode)).collect();
        let list = if names.is_empty() {
            loc::t("coalition.members_none", "加盟: なし")
        } else {
            loc::tf("coalition.members", "加盟: {list}（{n}）", &[("list", &names.join(&sep)), ("n", &names.len().to_string())])
        };
        let tip = HoiTooltip::new(loc::tf("coalition.members_title", "{name}への包囲網", &[("name", &name)]))
            .icon(Picto::Shield, theme::TEXT_PRIMARY)
            .line(if names.is_empty() { loc::t("coalition.members_none", "加盟: なし") } else { names.join(&sep) })
            .note(rule.clone());
        note_row(ui, ("coal_members", t.0), 5.0 * theme::U, None, theme::SPACE_SM + 28.0, &list, theme::small(), theme::TEXT_SECONDARY, tip);

        // 3 行目: 自陣営の操作 (観戦中・脱落後は描かない)。
        let Some(p) = me else {
            continue;
        };
        if world.same_top_realm(p, t) {
            let text = loc::t("coalition.against_you", "自陣営への包囲網（加盟国に宣戦すると全員参戦）");
            note_row(
                ui,
                ("coal_self", t.0),
                5.0 * theme::U,
                None,
                theme::SPACE_SM + 28.0,
                &text,
                theme::small(),
                theme::DANGER,
                text_tip(&loc::t("coalition.against_you_title", "自陣営への包囲網"), &text),
            );
        } else if world.in_coalition(p, t) {
            let tip = HoiTooltip::new(loc::tf("coalition.leave_title", "{name}への包囲網から離脱", &[("name", &name)]))
                .icon(Picto::Shield, theme::TEXT_PRIMARY)
                .line(loc::t("coalition.leave_line", "加盟をやめます"))
                .note(loc::t("coalition.leave_note", "戦争中に離脱すると、仲間の領土にいる部隊は戻されます"))
                .hint(loc::t("coalition.tap_hint", "タップで実行します"));
            if action_row(ui, ("coal_leave", t.0), &loc::t("coalition.leave", "包囲網から離脱"), theme::TEXT_PRIMARY, tip) {
                actions.push(InspectorAction::LeaveCoalition(t));
            }
        } else {
            let (rr, rt) = (snap.side_land_ratio(p), snap.side_land_ratio(t));
            let blocked: Option<String> = if rt < threshold || rr >= threshold || rr >= rt {
                Some(coalition_ineligible_reason_for(world, t, rr, rt))
            } else if world.at_war(p, t) {
                Some(loc::t("coalition.blocked.at_war", "参加不可: 標的と交戦中"))
            } else if world.is_allied(p, t) {
                Some(loc::t("coalition.blocked.allied", "参加不可: 標的と同盟中"))
            } else if let Some(days) = peace::truce_days_left(world, p, t) {
                Some(loc::tf("coalition.blocked.truce", "参加不可: 停戦中（あと {days} 日）", &[("days", &days.to_string())]))
            } else {
                world.coalition_of(p).map(|other| {
                    loc::tf("coalition.blocked.other", "参加不可: 別の包囲網に参加中（対{other}）", &[("other", &realm_display(world, other, mode))])
                })
            };
            if let Some(reason) = blocked {
                note_row(
                    ui,
                    ("coal_blocked", t.0),
                    theme::STRIP_H,
                    Some(theme::SURFACE_SUNK),
                    theme::SPACE_SM,
                    &reason,
                    theme::small(),
                    theme::TEXT_SECONDARY,
                    text_tip(&loc::t("coalition.cant_join", "包囲網に参加できません"), &reason),
                );
            } else {
                let tip = HoiTooltip::new(loc::tf("coalition.join_title", "{name}への包囲網に参加", &[("name", &name)]))
                    .icon(Picto::Shield, theme::TEXT_PRIMARY)
                    .line(rule.clone())
                    .hint(loc::t("coalition.tap_hint", "タップで実行します"));
                if action_row(ui, ("coal_join", t.0), &loc::t("coalition.join", "包囲網に参加"), theme::TEXT_PRIMARY, tip) {
                    actions.push(InspectorAction::JoinCoalition(t));
                }
            }
        }
    }
    // セクション末尾の区切り。
    let end = widgets::snap_rect(widgets::full_width_rect(ui, theme::SPACE_XS));
    widgets::paint_row_divider(ui.painter(), end);
}

// ---------------------------------------------------------------------------
// 陣営行の外交補足
// ---------------------------------------------------------------------------

/// 陣営の行の直下の 1 行 (同盟と包囲網の事実)。自陣営は `同盟: 0/1`、他陣営 (と観戦中の全陣営) は
/// 同盟国 (自陣営でないもの) と加わっている包囲網。何も無ければ描かない。
pub fn paint_realm_ties_line(ui: &mut egui::Ui, world: &World, player: Option<RealmId>, r: RealmId, mode: UiMode) {
    let Some(rules) = world.diplomacy_rules() else {
        return;
    };
    let coal = world.coalition_of(r);
    let coal_name = coal.map(|t| realm_display(world, t, mode));
    let text = if player.is_some_and(|p| world.same_top_realm(p, r)) {
        let (cur, max) = (world.ally_count(r).to_string(), rules.max_allies.to_string());
        match &coal_name {
            Some(ct) => loc::tf("diplomacy.ties.self_coalition", "同盟: {cur}/{max} ／ 包囲網: 対{target}", &[("cur", &cur), ("max", &max), ("target", ct)]),
            None => loc::tf("diplomacy.ties.self", "同盟: {cur}/{max}", &[("cur", &cur), ("max", &max)]),
        }
    } else {
        let allies: Vec<String> = world
            .allies_of(r)
            .into_iter()
            .filter(|&a| !player.is_some_and(|p| world.same_top_realm(p, a)))
            .map(|a| realm_display(world, a, mode))
            .collect();
        let allies_part = (!allies.is_empty())
            .then(|| loc::tf("diplomacy.ties.allies", "同盟: {list}", &[("list", &allies.join(&loc::t("diplomacy.list_sep", "・")))]));
        let coal_part = coal_name.as_ref().map(|ct| loc::tf("diplomacy.ties.coalition", "包囲網: 対{target}", &[("target", ct)]));
        match (allies_part, coal_part) {
            (None, None) => return,
            (Some(a), None) => a,
            (None, Some(c)) => c,
            (Some(a), Some(c)) => loc::tf("diplomacy.ties.both", "{allies} ／ {coalition}", &[("allies", &a), ("coalition", &c)]),
        }
    };
    let name = realm_display(world, r, mode);
    note_row(
        ui,
        ("dip_ties", r.0),
        5.0 * theme::U,
        None,
        10.0 * theme::U,
        &text,
        theme::small(),
        theme::TEXT_SECONDARY,
        text_tip(&name, &text),
    );
}

// ---------------------------------------------------------------------------
// 同盟の操作行
// ---------------------------------------------------------------------------

/// 外交パネルの陣営 `r` の行の直下の同盟の操作 (破棄・応答・提案中・提案の 1 行)。
/// 出せないときの理由は、押せない行を並べず (連打の元になるので) 主行のタグや自陣営の `同盟: 1/1` に任せる。
pub fn paint_alliance_row(
    ui: &mut egui::Ui,
    world: &World,
    snap: &gsg_core::DiplomacySnapshot,
    player: Option<RealmId>,
    r: RealmId,
    mode: UiMode,
    actions: &mut Vec<InspectorAction>,
) {
    let Some(rules) = world.diplomacy_rules() else {
        return;
    };
    let Some(p) = player else {
        return;
    };
    if world.same_top_realm(p, r) || world.at_war(p, r) || snap.is_realm_eliminated(p) || snap.is_realm_eliminated(r) {
        return;
    }
    let name = realm_display(world, r, mode);
    let today = world.clock().day_index();
    let me = world.top_realm(p);

    // 1. 同盟中: 破棄 (確認ダイアログへ)。
    if world.is_allied(p, r) {
        let tip = HoiTooltip::new(loc::tf("alliance.break_title", "{name}との同盟を破棄", &[("name", &name)]))
            .icon(Picto::Shield, theme::DANGER)
            .line(loc::tf("alliance.break_line", "破棄すると {days} 日間は停戦になり、お互いの領内にいる部隊は追放されます", &[("days", &rules.break_truce_days.to_string())]))
            .hint(loc::t("hud.dip.confirm_hint", "タップで確認ダイアログを開きます"));
        if action_row(ui, ("alliance_break", r.0), &loc::t("alliance.break", "同盟を破棄"), theme::DANGER, tip) {
            actions.push(InspectorAction::BreakAlliance(r));
        }
        return;
    }
    // 2. 相手 (人間) からの提案が答えを待っている / 3. 自分が出した提案が答えを待っている。
    if let Some(prop) = world.alliance_proposal_between(p, r) {
        let days = prop.expires_day.saturating_sub(today).to_string();
        if prop.to == me {
            let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::DIV_ROW_H));
            widgets::paint_row_divider(ui.painter(), row);
            let btn_w = 14.0 * theme::U;
            let btn_h = theme::MIN_TOUCH;
            let top = row.top() + widgets::snap((row.height() - btn_h) * 0.5);
            let no = Rect::from_min_size(Pos2::new(row.right() - theme::SPACE_SM - btn_w, top), Vec2::new(btn_w, btn_h));
            let yes = Rect::from_min_size(Pos2::new(no.left() - theme::SPACE_XS - btn_w, top), Vec2::new(btn_w, btn_h));
            let text = loc::tf("alliance.pending_you", "同盟の提案あり（あと {days} 日）", &[("days", &days)]);
            {
                let painter = ui.painter();
                let x0 = row.left() + theme::SPACE_SM;
                let g = widgets::layout_truncated(painter, &text, &theme::small(), theme::TEXT_PRIMARY, (yes.left() - theme::SPACE_SM - x0).max(1.0));
                painter.galley(widgets::snap_pos(Pos2::new(x0, row.center().y - g.size().y * 0.5)), g, theme::TEXT_PRIMARY);
            }
            let atlas = icons::atlas(ui.ctx());
            let yes_tip = HoiTooltip::new(loc::tf("alliance.accept_title", "{name}との同盟を受諾", &[("name", &name)]))
                .icon(Picto::Shield, theme::TEXT_PRIMARY)
                .line(alliance_one_line_rule())
                .hint(loc::t("alliance.accept_hint", "タップで受諾します"));
            if widgets::label_button(ui, ("alliance_yes", r.0), &atlas, yes, None, &loc::t("alliance.card.accept", "受諾"), true, false, yes_tip) {
                actions.push(InspectorAction::RespondAlliance { from: r, accept: true });
            }
            let no_tip = HoiTooltip::new(loc::tf("alliance.refuse_title", "{name}の同盟を拒否", &[("name", &name)]))
                .icon(Picto::Swords, theme::DANGER)
                .hint(loc::t("alliance.refuse_hint", "タップで拒否します"));
            if widgets::label_button(ui, ("alliance_no", r.0), &atlas, no, None, &loc::t("alliance.card.refuse", "拒否"), false, false, no_tip) {
                actions.push(InspectorAction::RespondAlliance { from: r, accept: false });
            }
        } else {
            let text = loc::tf("alliance.pending_them", "同盟を提案中（あと {days} 日）", &[("days", &days)]);
            note_row(ui, ("alliance_wait", r.0), theme::STRIP_H, Some(theme::SURFACE_SUNK), theme::SPACE_SM, &text, theme::small(), theme::TEXT_SECONDARY, text_tip(&name, &text));
        }
        return;
    }
    // 4. 停戦中: 主行の停戦タグに集約。5. 自分の同盟が上限: 自陣営の行の `同盟: 1/1` に集約。
    if peace::truce_days_left(world, p, r).is_some() || world.ally_count(p) >= usize::from(rules.max_allies) {
        return;
    }
    // 6. 相手側のハード制限 (理由を 1 行で見せる)。
    let limit = if let Some(days) = cooldown_days_left(world, p, r) {
        Some(loc::tf("alliance.blocked.cooldown", "同盟不可: 提案待ち（あと {days} 日）", &[("days", &days.to_string())]))
    } else if world.ally_count(r) >= usize::from(rules.max_allies) {
        Some(loc::t("alliance.blocked.their_limit", "同盟不可: 相手は同盟の上限"))
    } else if world.in_coalition(p, r) || world.in_coalition(r, p) {
        Some(loc::t("alliance.blocked.coalition", "同盟不可: 包囲網で対立中"))
    } else {
        None
    };
    if let Some(text) = limit {
        note_row(ui, ("alliance_limit", r.0), theme::STRIP_H, Some(theme::SURFACE_SUNK), theme::SPACE_SM, &text, theme::small(), theme::TEXT_SECONDARY, text_tip(&name, &text));
        return;
    }
    // 7. 提案できる: 講和の行と同じ作りの 2 行 (1 行目: 操作、2 行目: 受諾の見込み)。
    let is_ai = world.is_ai(world.top_realm(r));
    let verdict = is_ai.then(|| gsg_core::alliance_acceptance_with(world, snap, p, r));
    let inspectable = verdict.as_ref().is_some_and(is_inspectable_verdict);
    let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::DIV_ROW_H));
    let strip = Rect::from_min_max(Pos2::new(row.right() - INSPECT_STRIP_W, row.top()), row.max);
    let body = if inspectable { Rect::from_min_max(row.min, Pos2::new(strip.left(), row.bottom())) } else { row };
    let page = InspectPage::Alliance { proposer: p, target: r };
    let mut tip = HoiTooltip::new(loc::tf("alliance.propose_title", "{name}に同盟を提案", &[("name", &name)]))
        .icon(Picto::Shield, theme::TEXT_PRIMARY)
        .line(alliance_one_line_rule());
    if rules.reject_cooldown_days > 0 {
        tip = tip.note(loc::tf("alliance.propose_cooldown", "断られると {days} 日は同じ相手に提案できません", &[("days", &rules.reject_cooldown_days.to_string())]));
    }
    if let Some(v) = &verdict {
        let mark = if v.accept { MARK_OK } else { MARK_NG };
        tip = tip.colored(format!("{mark} {}", outlook_sentence(v.accept, &reason_text(v.reason))), if v.accept { theme::POSITIVE } else { theme::DANGER });
    }
    let tip = tip.hint(loc::t("alliance.propose_hint", "タップで提案します"));
    let t = widgets::touch(ui, body, ("alliance_propose", r.0), tip, TouchKind::Action);
    let look = widgets::cell_look(false, false, t.hovered);
    widgets::paint_cell(ui.painter(), row, look);
    let mut strip_hot = false;
    if inspectable {
        let st = widgets::touch(ui, strip, ("alliance_insp", r.0), HoiTooltip::new(loc::t("alliance.inspect_tip", "同盟の受諾の見込みの内訳")), TouchKind::Inspect);
        strip_hot = st.hovered || st.pressed;
        if st.fired {
            actions.push(InspectorAction::Inspect(page.clone()));
        }
        if strip_hot && !st.pressed {
            actions.push(InspectorAction::Hover(page));
        }
    }
    let painter = ui.painter();
    let edge = body.right() - theme::SPACE_SM;
    widgets::paint_chevron_right(painter, row, edge, theme::TEXT_PRIMARY);
    let right = edge - widgets::CHEVRON_SLOT;
    if inspectable {
        let fill = if strip_hot { theme::SURFACE_BG } else { theme::SURFACE_SUNK };
        let inner = Rect::from_min_max(Pos2::new(strip.left() + 1.0, strip.top() + 1.5), Pos2::new(strip.right() - 1.5, strip.bottom() - 1.5));
        painter.rect_filled(inner, egui::CornerRadius::ZERO, fill);
        let x = widgets::snap(strip.left()) + 0.5;
        painter.line_segment([Pos2::new(x, strip.top() + 1.5), Pos2::new(x, strip.bottom() - 1.5)], theme::HAIRLINE_STROKE);
        widgets::paint_text_center(painter, inner, &loc::t("peace.inspect_btn", "内訳"), &theme::small(), theme::TEXT_PRIMARY);
    }
    let x0 = row.left() + theme::SPACE_SM;
    let title = widgets::layout_truncated(painter, &loc::t("alliance.propose", "同盟を提案"), &theme::body(), look.fg, (right - x0).max(1.0));
    painter.galley(widgets::snap_pos(Pos2::new(x0, row.top() + 4.0)), title, look.fg);
    let line2 = Rect::from_min_size(Pos2::new(row.left(), row.top() + 24.0), Vec2::new(row.width(), 16.0));
    let mut x = x0;
    let sentence = match &verdict {
        Some(v) => {
            let (mark, color) = if v.accept { (MARK_OK, theme::POSITIVE) } else { (MARK_NG, theme::DANGER) };
            x += widgets::paint_text_left(painter, line2, x, mark, &theme::small(), color) + theme::SPACE_XS;
            outlook_sentence(v.accept, &reason_text(v.reason))
        }
        None => loc::t("alliance.they_answer", "相手が答えます"),
    };
    let galley = widgets::layout_truncated(painter, &sentence, &theme::small(), theme::TEXT_SECONDARY, (right - x).max(1.0));
    painter.galley(widgets::snap_pos(Pos2::new(x, line2.center().y - galley.size().y * 0.5)), galley, theme::TEXT_SECONDARY);
    if t.fired {
        actions.push(InspectorAction::ProposeAlliance(r));
    }
}

// ---------------------------------------------------------------------------
// 受諾の見込みの内訳 (インスペクトカードのページ)
// ---------------------------------------------------------------------------

/// 受諾の見込みの 1 要因 (コアの [`AllianceFactors`] の項。正 = 相手が同盟に前向き)。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AllianceTerm {
    SharedEnemy,
    CommonThreat,
    StrongPower,
    Neighbor,
    ExistingAllies,
}

impl AllianceTerm {
    pub const ALL: [AllianceTerm; 5] = [
        AllianceTerm::SharedEnemy,
        AllianceTerm::CommonThreat,
        AllianceTerm::StrongPower,
        AllianceTerm::Neighbor,
        AllianceTerm::ExistingAllies,
    ];

    pub fn key(self) -> &'static str {
        match self {
            AllianceTerm::SharedEnemy => "shared_enemy",
            AllianceTerm::CommonThreat => "common_threat",
            AllianceTerm::StrongPower => "strong_power",
            AllianceTerm::Neighbor => "neighbor",
            AllianceTerm::ExistingAllies => "existing_allies",
        }
    }

    /// 要因の名前 (文言の表 `alliance.factor.<名前>`)。
    pub fn label(self) -> String {
        let default = match self {
            AllianceTerm::SharedEnemy => "共通の敵",
            AllianceTerm::CommonThreat => "共通の脅威",
            AllianceTerm::StrongPower => "強国への警戒",
            AllianceTerm::Neighbor => "隣国との関係",
            AllianceTerm::ExistingAllies => "相手の既存の同盟",
        };
        loc::t(&format!("alliance.factor.{}", self.key()), default)
    }

    /// 要因の 1 行の決まり (文言の表 `alliance.factor.<名前>.rule`)。
    pub fn rule(self) -> String {
        let default = match self {
            AllianceTerm::SharedEnemy => "同じ相手と戦争中なら、同盟に前向きになります。",
            AllianceTerm::CommonThreat => "隣り合う大国が共通の脅威なら、同盟に前向きになります。",
            AllianceTerm::StrongPower => "どちらかが一定以上の大国だと警戒され、同盟に消極的になります。",
            AllianceTerm::Neighbor => "隣り合う陣営どうしは国境の摩擦が起きやすく、通常は同盟に消極的になります（シナリオ設定により前向きになることもあります）。",
            AllianceTerm::ExistingAllies => "相手がすでにほかの陣営と同盟しているほど、新たな同盟には消極的になります。",
        };
        loc::t(&format!("alliance.factor.{}.rule", self.key()), default)
    }

    /// 要因の値 (正 = 相手が同盟に前向き)。
    pub fn value(self, f: &AllianceFactors) -> Fixed {
        match self {
            AllianceTerm::SharedEnemy => f.shared_enemy,
            AllianceTerm::CommonThreat => f.common_threat,
            AllianceTerm::StrongPower => f.strong_power,
            AllianceTerm::Neighbor => f.neighbor,
            AllianceTerm::ExistingAllies => f.existing_allies,
        }
    }
}

/// 値の符号の損得 (**講和と逆**: 正 = 相手が同盟に前向き = 提案に有利)。
pub fn alliance_factor_tone(v: Fixed) -> Tone {
    match v.cmp(&Fixed::ZERO) {
        std::cmp::Ordering::Greater => Tone::Good,
        std::cmp::Ordering::Less => Tone::Bad,
        std::cmp::Ordering::Equal => Tone::Neutral,
    }
}

fn sign_note() -> String {
    loc::t("alliance.sign_note", "＋は同盟に前向きな理由、－は消極的な理由")
}

fn totals(f: &AllianceFactors) -> Vec<Line> {
    vec![
        Line::value(
            loc::t("alliance.total_score", "同盟の意欲（合計）"),
            signed(f.score),
            if f.score >= f.threshold { Tone::Good } else { Tone::Bad },
            false,
        ),
        Line::value(loc::t("alliance.threshold", "受諾の閾値（以上で受諾）"), num(f.threshold), Tone::Neutral, true),
    ]
}

/// 同盟の受諾の見込みの内訳のページ: 見込みの 1 行・要因ごとの値 (押すとその要因のページ)・合計と閾値。
pub fn build_view(world: &World, proposer: RealmId, target: RealmId, mode: UiMode) -> CardView {
    let v = gsg_core::alliance_acceptance(world, proposer, target);
    let f = v.factors;
    let mark = if v.accept { MARK_OK } else { MARK_NG };
    let sentence = outlook_sentence(v.accept, &reason_text(v.reason));
    let mut body = vec![
        Line::Text { text: format!("{mark} {sentence}"), tone: if v.accept { Tone::Good } else { Tone::Bad }, emphasis: true },
        Line::text(sign_note()),
    ];
    for term in AllianceTerm::ALL {
        let value = term.value(&f);
        if value == Fixed::ZERO {
            continue;
        }
        body.push(Line::Row(RowView {
            name: term.label(),
            sub: None,
            value: signed(value),
            tone: alliance_factor_tone(value),
            remaining_days: None,
            go: Some(InspectPage::AllianceTerm { proposer, target, term }),
        }));
    }
    CardView {
        icon: Picto::Shield,
        title: loc::t("alliance.view_title", "同盟の見込み"),
        subtitle: Some(realm_display(world, target, mode)),
        switchers: Vec::new(),
        head: Vec::new(),
        body,
        foot: totals(&f),
    }
}

/// 受諾の見込みの 1 要因のページ: 値と 1 行の決まり。
pub fn term_view(world: &World, proposer: RealmId, target: RealmId, term: AllianceTerm, mode: UiMode) -> CardView {
    let f = gsg_core::alliance_acceptance(world, proposer, target).factors;
    let value = term.value(&f);
    let body = vec![
        Line::value(loc::t("peace.factor_value", "この要因の値"), signed(value), alliance_factor_tone(value), false),
        Line::Text { text: term.rule(), tone: Tone::Neutral, emphasis: true },
        Line::text(sign_note()),
    ];
    CardView {
        icon: Picto::Shield,
        title: term.label(),
        subtitle: Some(realm_display(world, target, mode)),
        switchers: Vec::new(),
        head: Vec::new(),
        body,
        foot: totals(&f),
    }
}

// ---------------------------------------------------------------------------
// AI からの同盟の提案カード
// ---------------------------------------------------------------------------

/// AI からの同盟の提案カード (非モーダル)。`受諾` / `拒否` の 1 タップで `RespondAlliance` を返す。
///
/// 提案が無ければ何も出さない。複数あるときは先頭 (`from` 昇順) を出し、見出しに残りの件数を添える。
pub fn proposal_card(ctx: &egui::Context, world: &World, player: RealmId, mode: UiMode) -> Vec<InspectorAction> {
    let mut actions = Vec::new();
    let proposals = world.alliance_proposals_to(player);
    let Some(prop) = proposals.first().copied() else {
        return actions;
    };
    let atlas = icons::atlas(ctx);
    let (left, w, bottom) = peace::card_slot(ctx);
    let from_name = realm_display(world, prop.from, mode);
    let days_left = prop.expires_day.saturating_sub(world.clock().day_index());
    let more = if proposals.len() > 1 {
        loc::tf("alliance.card.more", "（ほか {n} 件）", &[("n", &(proposals.len() - 1).to_string())])
    } else {
        String::new()
    };
    let title = loc::tf("alliance.card.title", "{from}が同盟を提案{more}", &[("from", &from_name), ("more", &more)]);
    let right = loc::tf("peace.card.days_left", "あと {n} 日", &[("n", &days_left.to_string())]);
    let deadline = loc::tf(
        "alliance.card.deadline",
        "期限 {date}（あと {days} 日）",
        &[("date", &peace::date_text(world, prop.expires_day)), ("days", &days_left.to_string())],
    );
    let safe = theme::safe_insets(ctx);
    egui::Area::new(proposal_card_id())
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(left + safe.left, -(bottom + safe.bottom)))
        .show(ctx, |ui| {
            widgets::bw_panel_frame().show(ui, |ui| {
                ui.set_width(w - 2.0 * theme::PANEL_BORDER_WIDTH);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                peace::card_header(ui, &atlas, Picto::Shield, &title, &right);
                let lines = [
                    (loc::t("alliance.card.name", "防衛同盟"), theme::body(), theme::TEXT_PRIMARY, theme::STRIP_H),
                    (alliance_card_rule(), theme::small(), theme::TEXT_PRIMARY, 5.0 * theme::U),
                    (deadline.clone(), theme::small(), theme::TEXT_SECONDARY, 5.0 * theme::U),
                ];
                for (text, font, color, h) in lines {
                    let row = widgets::full_width_rect(ui, h);
                    let g = widgets::layout_truncated(ui.painter(), &text, &font, color, row.width() - 2.0 * theme::SPACE_SM);
                    let pos = Pos2::new(row.left() + theme::SPACE_SM, row.center().y - g.size().y * 0.5);
                    ui.painter().galley(widgets::snap_pos(pos), g, color);
                }
                ui.add_space(theme::SPACE_XS);
                let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::ACTION_H));
                let inner = Rect::from_min_max(Pos2::new(row.left() + theme::SPACE_XS, row.top()), Pos2::new(row.right() - theme::SPACE_XS, row.bottom()));
                let half = widgets::snap((inner.width() - theme::SPACE_XS) * 0.5);
                let yes = Rect::from_min_size(inner.min, Vec2::new(half, inner.height()));
                let no = Rect::from_min_max(Pos2::new(yes.right() + theme::SPACE_XS, inner.top()), inner.max);
                let yes_tip = HoiTooltip::new(loc::t("alliance.card.accept_title", "同盟を受諾"))
                    .icon(Picto::Shield, theme::TEXT_PRIMARY)
                    .line(alliance_one_line_rule())
                    .hint(loc::t("alliance.card.accept_hint", "タップで受諾します"));
                if widgets::label_button(ui, "alliance_card_yes", &atlas, yes, Some(Glyph::Picto(Picto::Shield)), &loc::t("alliance.card.accept", "受諾"), true, false, yes_tip) {
                    actions.push(InspectorAction::RespondAlliance { from: prop.from, accept: true });
                }
                let no_tip = HoiTooltip::new(loc::t("alliance.card.refuse_title", "同盟を拒否"))
                    .icon(Picto::Flag, theme::TEXT_PRIMARY)
                    .line(loc::t("alliance.card.refuse_line", "同盟は結びません"))
                    .hint(loc::t("alliance.card.refuse_hint", "タップで拒否します"));
                if widgets::label_button(ui, "alliance_card_no", &atlas, no, Some(Glyph::Picto(Picto::Flag)), &loc::t("alliance.card.refuse", "拒否"), false, false, no_tip) {
                    actions.push(InspectorAction::RespondAlliance { from: prop.from, accept: false });
                }
                ui.add_space(theme::SPACE_XS);
            });
        });
    actions
}

// ---------------------------------------------------------------------------
// 確認ダイアログの文面
// ---------------------------------------------------------------------------

/// 宣戦の確認の本文。外交のシナリオで自動参戦する陣営がいれば、その予告を足す。
/// それ以外は従来の文面のまま (外交の無いシナリオ・観戦・参戦者なし)。
pub fn declare_war_confirm_body(world: &World, player: Option<RealmId>, target: RealmId, mode: UiMode) -> String {
    let base = loc::tf(
        "confirm.war.body",
        "{realm}に宣戦布告します。戦争は外交パネルの講和で終えられます{suffix}。よろしいですか？",
        &[("realm", &realm_display(world, target, mode)), ("suffix", &peace::truce_suffix(world))],
    );
    let Some(player) = player else {
        return base;
    };
    let callers = world.preview_war_callers(player, target);
    if world.diplomacy_rules().is_none() || callers.is_empty() {
        return base;
    }
    let list_sep = loc::t("diplomacy.war.list_sep", "、");
    let tag_sep = loc::t("diplomacy.tag_sep", "・");
    let item = |c: &WarCallerPreview| -> String {
        let mut tags = vec![match c.kind {
            WarCallKind::AllianceDefense => loc::t("diplomacy.war.tag_alliance", "同盟"),
            WarCallKind::CoalitionDefense | WarCallKind::CoalitionOffense => loc::t("diplomacy.war.tag_coalition", "包囲網"),
        }];
        // 防衛側に回るときだけ、自陣営との同盟・停戦が破られる (攻勢の包囲網の相手は標的で、コアが同盟・停戦を除外済み)。
        if c.joins_defender {
            if world.is_allied(player, c.realm) {
                tags.push(loc::t("diplomacy.war.note_break_alliance", "自陣営との同盟破棄"));
            }
            if world.truce_until(player, c.realm).is_some() {
                tags.push(loc::t("diplomacy.war.note_break_truce", "停戦破棄"));
            }
        }
        loc::tf("diplomacy.war.item", "{name}（{tags}）", &[("name", &realm_display(world, c.realm, mode)), ("tags", &tags.join(&tag_sep))])
    };
    let defenders: Vec<String> = callers.iter().filter(|c| c.joins_defender).map(&item).collect();
    let attackers: Vec<String> = callers.iter().filter(|c| !c.joins_defender).map(&item).collect();
    let mut lines = Vec::new();
    if !defenders.is_empty() {
        lines.push(loc::tf("diplomacy.war.defenders", "自動で敵側に参戦: {list}", &[("list", &defenders.join(&list_sep))]));
    }
    if !attackers.is_empty() {
        lines.push(loc::tf("diplomacy.war.attackers", "自動で味方側に参戦: {list}", &[("list", &attackers.join(&list_sep))]));
    }
    let extra = lines.join("\n");
    loc::tf(
        "confirm.war.body_with_callers",
        "{realm}に宣戦布告します。戦争は外交パネルの講和で終えられます{suffix}。\n\n{callers}\n\nよろしいですか？",
        &[
            ("realm", &realm_display(world, target, mode)),
            ("suffix", &peace::truce_suffix(world)),
            ("callers", &extra),
        ],
    )
}

/// 同盟の破棄の確認の本文 (停戦の日数と、お互いの領内の部隊の追放を明記する)。
pub fn break_alliance_confirm_body(world: &World, target: RealmId, mode: UiMode) -> String {
    let name = realm_display(world, target, mode);
    // コアの検証では 1 以上だが、念のため 0 の場合は停戦の文を出さない。
    let days = world.diplomacy_rules().map_or(0, |r| r.break_truce_days);
    if days > 0 {
        loc::tf(
            "confirm.break_alliance.body",
            "{realm}との同盟を破棄します。破棄すると {days} 日間は停戦となり、お互いの領内にいる部隊は追放されます。よろしいですか？",
            &[("realm", &name), ("days", &days.to_string())],
        )
    } else {
        loc::tf(
            "confirm.break_alliance.body_no_truce",
            "{realm}との同盟を破棄します。お互いの領内にいる部隊は追放されます。よろしいですか？",
            &[("realm", &name)],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(reason: AllianceReason) -> AllianceVerdict {
        AllianceVerdict { accept: false, reason, factors: AllianceFactors::default() }
    }

    #[test]
    fn only_the_eight_computed_reasons_open_the_breakdown() {
        let inspectable: Vec<&str> = AllianceReason::ALL.iter().filter(|r| is_inspectable_verdict(&verdict(**r))).map(|r| r.code()).collect();
        assert_eq!(inspectable.len(), 8, "{inspectable:?}");
        for r in AllianceReason::ALL {
            let computed = matches!(
                r.code(),
                "shared_enemy" | "common_threat" | "neighbor" | "willing" | "strong_power" | "border_rivalry" | "has_allies" | "not_interested"
            );
            assert_eq!(is_inspectable_verdict(&verdict(r)), computed, "{}", r.code());
        }
    }

    #[test]
    fn factor_signs_are_good_when_positive_unlike_peace() {
        let one: Fixed = "1".parse().unwrap();
        assert_eq!(alliance_factor_tone(one), Tone::Good);
        assert_eq!(alliance_factor_tone(-one), Tone::Bad);
        assert_eq!(alliance_factor_tone(Fixed::ZERO), Tone::Neutral);
    }

    #[test]
    fn terms_have_distinct_keys_labels_and_rules() {
        let keys: std::collections::BTreeSet<&str> = AllianceTerm::ALL.iter().map(|t| t.key()).collect();
        assert_eq!(keys.len(), AllianceTerm::ALL.len());
        for t in AllianceTerm::ALL {
            assert!(!t.label().is_empty() && !t.rule().is_empty() && !t.rule().contains('\n'), "{}", t.key());
        }
        for r in AllianceReason::ALL {
            assert_eq!(reason_text(r), r.text_ja(), "{}: 日本語は既定のまま", r.code());
        }
    }

    #[test]
    fn one_line_rules_are_single_lines() {
        for s in [alliance_one_line_rule(), alliance_card_rule()] {
            assert!(!s.contains('\n') && !s.trim().is_empty(), "{s}");
        }
        assert_eq!(outlook_sentence(true, "共通の敵がいる"), "相手は受けそう（共通の敵がいる）");
        assert_eq!(outlook_sentence(false, "隣国が警戒している"), "相手は受けない（隣国が警戒している）");
    }
}
