//! プレイヤー向けのエラー文言。
//!
//! `gsg-core` の `CommandError` の `Display` は CLI・ログ互換のため `国 1 の資源が足りません (必要 40 / 保有 4.4) /
//! insufficient stockpile` のように内部 ID と英語の併記を含む。画面 (トースト・政策パネル・県パネルの注記) には
//! そのまま出さず、ここで `物資が足りません (必要 40.0 / 現在 4.4)` のような自然な日本語へ整形する
//! (`gsg-core` 側の文言は変えない)。

use gsg_core::{CommandError, Fixed, ProvinceId, RealmId, ResourceId, World};

use super::{format_fixed1, loc};

/// 資源の表示名 (添字 0 はシナリオの `labels.resource`、それ以外はカタログの名前。表示言語の表を優先)。
pub fn resource_name(world: &World, index: usize) -> String {
    loc::resource_name_of(world, index).unwrap_or_else(|| loc::t("error.resource", "資源"))
}

/// `物資が足りません (必要 60.0 / 現在 13.2)`。
pub fn shortage_text(name: &str, need: Fixed, have: Fixed) -> String {
    loc::tf("error.shortage", "{name}が足りません (必要 {need} / 現在 {have})", &[("name", name), ("need", &format_fixed1(need)), ("have", &format_fixed1(have))])
}

/// `CommandError` をプレイヤー向けの 1 行にする。内部 ID (`国 1`・`プロヴィンス 3`) と英語の併記は出さない。
pub fn command_error_text(world: &World, e: &CommandError) -> String {
    match e {
        CommandError::InsufficientStockpile { need, have, .. } => shortage_text(&resource_name(world, 0), *need, *have),
        CommandError::InsufficientResource { resource, need, have, .. } => {
            let name = world
                .catalog
                .resource_by_id(resource)
                .map_or_else(|| loc::t("error.resource", "資源"), |r| resource_name(world, usize::from(r.0)));
            shortage_text(&name, *need, *have)
        }
        CommandError::BattleInProgress(_) => loc::t("error.battle_recruit", "戦闘中のため編成できません"),
        CommandError::ProvinceNotOwned { .. } => loc::t("error.occupied_recruit", "占領地では編成できません"),
        CommandError::RecruitDisabled => loc::t("error.recruit_disabled", "このシナリオでは部隊を編成できません"),
        CommandError::Truce { until_day, .. } => {
            let days = until_day.saturating_sub(world.clock().day_index());
            loc::tf("error.truce", "停戦中のため宣戦布告できません（あと {days} 日）", &[("days", &days.to_string())])
        }
        CommandError::PeaceProposalPending { .. } => loc::t("error.peace_pending", "すでに講和を提案しています"),
        CommandError::NotAtWar { .. } => loc::t("error.not_at_war", "戦争中ではありません"),
        CommandError::NoPeaceProposal { .. } => loc::t("error.no_peace_proposal", "講和の提案はありません（期限切れかもしれません）"),
        CommandError::DecisionUnavailable { reason, .. } => scrub_debug(world, reason),
        CommandError::ProjectUnavailable { reason, .. } => {
            translate_project_reason(reason).unwrap_or_else(|| scrub_debug(world, reason))
        }
        CommandError::ProjectNotActive(_) | CommandError::UnknownProject(_) => {
            loc::t("error.project.not_active", "もう進めていません")
        }
        // M6: 外交 (同盟・包囲網)。内部 ID (`国 N`) は出さず、日本語の 1 行 (英語表示では英語) にする。
        CommandError::DiplomacyDisabled => loc::t("diplomacy.error.disabled", "このシナリオでは外交（同盟・包囲網）を使えません"),
        CommandError::Allied { .. } => loc::t("diplomacy.error.allied", "同盟国には宣戦できません（先に同盟を破棄してください）"),
        CommandError::NotAllied { .. } => loc::t("diplomacy.error.not_allied", "同盟していません"),
        CommandError::AlreadyAllied { .. } => loc::t("diplomacy.error.already_allied", "すでに同盟しています"),
        CommandError::AllianceLimitReached { realm, max } => loc::tf(
            "diplomacy.error.limit",
            "{name}は同盟の上限（{max}）に達しています",
            &[("name", &super::realm_display(world, *realm, super::UiMode::Player)), ("max", &max.to_string())],
        ),
        CommandError::AllianceProposalPending { .. } => loc::t("diplomacy.error.proposal_pending", "すでに同盟を提案しています（返事を待っています）"),
        CommandError::NoAllianceProposal { .. } => loc::t("diplomacy.error.no_proposal", "同盟の提案はありません（期限切れかもしれません）"),
        CommandError::AllianceCooldown { until_day, .. } => {
            let days = until_day.saturating_sub(world.clock().day_index());
            loc::tf("diplomacy.error.cooldown", "同盟を提案できるまで、あと {days} 日です", &[("days", &days.to_string())])
        }
        CommandError::RealmEliminated(realm) => loc::tf(
            "diplomacy.error.eliminated",
            "{name}は脱落しています",
            &[("name", &super::realm_display(world, *realm, super::UiMode::Player))],
        ),
        CommandError::CoalitionIneligible { realm, target, .. } => super::diplomacy::coalition_ineligible_reason(world, *realm, *target),
        CommandError::AlreadyInCoalition { .. } => loc::t("diplomacy.error.already_in_coalition", "すでに包囲網に参加しています"),
        CommandError::NotInCoalition { .. } => loc::t("diplomacy.error.not_in_coalition", "その包囲網には参加していません"),
        other => scrub_debug(world, &other.to_string()),
    }
}

/// コアが組み立てた文言を画面用に整える: 末尾の英語の併記 (` / insufficient stockpile`) を切り、
/// 内部 ID の `国 N` / `プロヴィンス N` を表示名 (`東日本連邦` / `東京都`) に置き換え、`保有` を `現在` にする。
/// 名前の無い ID は「その陣営」「その地点」にする (内部 ID は出さない)。
pub fn scrub_debug(world: &World, text: &str) -> String {
    // 末尾の英語の併記 (" / " のあとが ASCII だけで英字を含む) を切り落とす。
    let mut cut = text.len();
    for (i, _) in text.match_indices(" / ") {
        let rest = &text[i + 3..];
        if rest.is_ascii() && rest.chars().any(|c| c.is_ascii_alphabetic()) {
            cut = i;
            break;
        }
    }
    // 英語の表示では、コアの文言の英語の併記 (`unknown unit` など) をそのまま使う。
    if loc::active_lang() == loc::Lang::En {
        if cut < text.len() {
            let tail = text[cut + 3..].trim();
            let mut chars = tail.chars();
            if let Some(first) = chars.next() {
                return first.to_uppercase().chain(chars).collect();
            }
        } else if let Some(translated) = translate_decision_reason(text.trim()) {
            return translated;
        }
    }
    let text = replace_ids(&text[..cut], "国 ", |n| {
        world.realm(RealmId(n)).map_or_else(|| loc::t("error.that_realm", "その陣営"), loc::realm_name_of)
    });
    let text = replace_ids(&text, "プロヴィンス ", |n| {
        world.province(ProvinceId(n)).map_or_else(|| loc::t("error.that_place", "その地点"), loc::province_name_of)
    });
    text.replace("保有 ", "現在 ").trim().to_string()
}

/// `prefix` の直後に数字が続く箇所 (`国 12`) を `name(12)` に置き換える (直後の日本語との間の空白も詰める)。
fn replace_ids(text: &str, prefix: &str, name: impl Fn(u16) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(prefix) {
        let after = &rest[i + prefix.len()..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        match after[..digits].parse::<u16>() {
            Ok(n) if digits > 0 => {
                out.push_str(&rest[..i]);
                out.push_str(&name(n));
                rest = &after[digits..];
                // `国 1 と` の ID と日本語の間の空白は、名前にしたら要らない。
                if let Some(next) = rest.strip_prefix(' ').filter(|r| r.chars().next().is_some_and(|c| !c.is_ascii())) {
                    rest = next;
                }
            }
            _ => {
                out.push_str(&rest[..i + prefix.len()]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `gsg-core::World::decision_check` が返す日本語のみの理由を英語表示向けに `loc` キーへ写像する。
fn translate_decision_reason(reason: &str) -> Option<String> {
    if let Some(days) = reason.strip_prefix("あと ").and_then(|s| s.strip_suffix(" 日は実行できません")) {
        if !days.is_empty() && days.bytes().all(|b| b.is_ascii_digit()) {
            return Some(loc::tf("error.decision.cooldown", "あと {days} 日は実行できません", &[("days", days)]));
        }
    }
    match reason {
        "決定がありません" => Some(loc::t("error.decision.not_found", "決定がありません")),
        "陣営がありません" => Some(loc::t("error.decision.no_realm", "陣営がありません")),
        "宗主のいる陣営は決定を実行できません" => Some(loc::t("error.decision.subject_forbidden", "宗主のいる陣営は決定を実行できません")),
        "決着がついています" => Some(loc::t("error.decision.match_ended", "決着がついています")),
        "脱落しています" => Some(loc::t("error.decision.eliminated", "脱落しています")),
        "条件を満たしていません (表示されない)" => Some(loc::t("error.decision.hidden", "条件を満たしていません (表示されない)")),
        "実行済みです (1 回だけ)" => Some(loc::t("error.decision.already_used", "実行済みです (1 回だけ)")),
        "条件を満たしていません" => Some(loc::t("error.decision.condition_not_met", "条件を満たしていません")),
        _ => None,
    }
}

/// 政策 (決定) を実行できない理由の 1 行。資源不足なら不足した資源を名指しして必要量と現在量を添え、
/// それ以外はコアの文言から内部 ID・英語の併記を除く。
pub fn decision_block_text(world: &World, realm: RealmId, cost: &[Fixed], reason: &str) -> String {
    if reason.contains("足りません") || reason.contains("insufficient") {
        for (i, &need) in cost.iter().enumerate() {
            if need <= Fixed::ZERO {
                continue;
            }
            let have = world.stockpile_of(realm, ResourceId(i as u16));
            if have < need {
                return shortage_text(&resource_name(world, i), need, have);
            }
        }
    }
    scrub_debug(world, reason)
}

/// `World::project_check` の理由 (日本語のみ) を画面の文言にする。知らないものは `None`。
fn translate_project_reason(reason: &str) -> Option<String> {
    let (key, text) = match reason {
        "陣営がありません" => ("error.decision.no_realm", "陣営がありません"),
        "宗主のいる陣営は始められません" => ("error.project.subject", "宗主のいる陣営は始められません"),
        "決着がついています" => ("error.decision.match_ended", "決着がついています"),
        "脱落しています" => ("error.decision.eliminated", "脱落しています"),
        "同じ対象で進めています" => ("error.project.running", "同じ対象で進めています"),
        "枠が空いていません" => ("error.project.no_slot", "枠が空いていません"),
        "完了済みです (1 回だけ)" => ("error.project.done", "完了済みです (1 回だけ)"),
        "別の対象で進めています (1 回だけ)" => ("error.project.once_running", "別の対象で進めています (1 回だけ)"),
        "条件を満たしていません (表示されない)" | "条件を満たしていません" => {
            ("error.decision.condition_not_met", "条件を満たしていません")
        }
        "自分の国は対象にできません" => ("error.project.own_realm", "自分の国は対象にできません"),
        "独立していないか、脱落した国は対象にできません" => ("error.project.gone_realm", "独立していないか、脱落した国は対象にできません"),
        "自国の領土ではありません" => ("error.project.not_owned", "自国の領土ではありません"),
        "占領されています" => ("error.project.occupied", "占領されています"),
        _ => return None,
    };
    Some(loc::t(key, text))
}

/// M7d-2: 施設の条件の理由 (id が入る) を、表示名の入った文言にする。知らないものは `None`。
fn translate_building_reason(world: &World, reason: &str) -> Option<String> {
    let data = world.buildings();
    let inner = |head: &str, tail: &str| reason.strip_prefix(head)?.strip_suffix(tail);
    let building = |id: &str| data.index(id).and_then(|i| data.get(i)).map(super::buildings::building_name);
    let group = |id: &str| data.group_index(id).map(|i| loc::t(&data.groups()[i].name, id));
    let (key, text, name) = if let Some(id) = inner("取り除く施設 `", "` がありません") {
        ("error.project.nothing_to_remove", "取り除く{name}がありません", building(id)?)
    } else if let Some(id) = inner("施設 `", "` は最大レベルです (建設中を含む)") {
        ("error.project.max_level", "{name}は最大レベルです（建設中を含む）", building(id)?)
    } else {
        let id = inner("施設の枠 `", "` が空いていません")?;
        ("error.project.no_building_slot", "{name}の枠が空いていません", group(id)?)
    };
    Some(loc::tf(key, text, &[("name", &name)]))
}

/// プロジェクトを始められない理由の 1 行。資源不足は不足した資源と必要量・現在量を添える。
pub fn project_block_text(world: &World, realm: RealmId, cost: &[Fixed], reason: &str) -> String {
    translate_building_reason(world, reason)
        .or_else(|| translate_project_reason(reason))
        .unwrap_or_else(|| decision_block_text(world, realm, cost, reason))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_replaces_internal_ids_with_names_and_drops_the_english_tail() {
        let world = prototype();
        let raw = "国 1 の資源が足りません (必要 40 / 保有 4.4) / insufficient stockpile";
        let s = scrub_debug(&world, raw);
        assert!(!s.contains("国 1") && !s.contains("insufficient") && !s.contains("保有"), "{s}");
        assert!(s.ends_with("の資源が足りません (必要 40 / 現在 4.4)") && !s.starts_with('の'), "{s}");
        // 内部 ID は名前になり、文が崩れない。
        let s = scrub_debug(&world, "国 1 と国 2 は同じ陣営です");
        assert!(!s.contains("国 ") && s.contains("と") && !s.starts_with('と'), "{s}");
        let s = scrub_debug(&world, "プロヴィンス 3 は国 999 が支配していません");
        assert!(!s.contains("プロヴィンス 3") && s.contains("その陣営が支配"), "{s}");
        // 英語の併記・ID の無い文は変えない。
        assert_eq!(scrub_debug(&world, "あと 12 日は実行できません"), "あと 12 日は実行できません");
        assert_eq!(scrub_debug(&world, "実行済みです (1 回だけ)"), "実行済みです (1 回だけ)");
    }

    #[test]
    fn diplomacy_errors_read_in_japanese_without_internal_ids_or_an_english_tail() {
        use gsg_core::CommandError as E;
        let world = gsg_core::load_from_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/japan_regions")).expect("japan_regions");
        let (a, b) = (world.realms[0].id, world.realms[1].id);
        let errors = [
            E::DiplomacyDisabled,
            E::Allied { a, b },
            E::NotAllied { a, b },
            E::AlreadyAllied { a, b },
            E::AllianceLimitReached { realm: a, max: 1 },
            E::AllianceProposalPending { a, b },
            E::NoAllianceProposal { from: a, to: b },
            E::AllianceCooldown { a, b, until_day: 99 },
            E::RealmEliminated(a),
            E::CoalitionIneligible { realm: a, target: b, reason: "標的の支配率が足りません".into() },
            E::AlreadyInCoalition { realm: a, target: b },
            E::NotInCoalition { realm: a, target: b },
        ];
        for e in &errors {
            let s = command_error_text(&world, e);
            assert!(!s.trim().is_empty() && !s.contains("国 ") && !s.contains(" / ") && !s.contains("Error"), "{e:?}: `{s}`");
        }
    }

    fn prototype() -> World {
        gsg_core::load_from_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype"))
            .expect("assets/prototype を読み込めること")
    }

    #[test]
    fn shortage_text_names_the_resource_and_shows_need_and_have() {
        let need: Fixed = "60".parse().unwrap();
        let have: Fixed = "13.2".parse().unwrap();
        assert_eq!(shortage_text("物資", need, have), "物資が足りません (必要 60.0 / 現在 13.2)");
    }

    #[test]
    fn english_error_texts_use_the_english_tail_and_the_english_templates() {
        use crate::ui::loc::{set_active, Lang};
        set_active(Lang::En, &std::sync::Arc::default());
        let world = prototype();
        let need: Fixed = "60".parse().unwrap();
        let have: Fixed = "13.2".parse().unwrap();
        assert_eq!(shortage_text("Supplies", need, have), "Not enough Supplies (need 60.0 / have 13.2)");
        let e = CommandError::InsufficientStockpile { realm: RealmId(1), need, have };
        let text = command_error_text(&world, &e);
        assert!(text.starts_with("Not enough ") && text.ends_with("(need 60.0 / have 13.2)"), "{text}");
        assert!(!text.contains("国 1") && !text.contains("保有"), "{text}");
        let raw = "国 1 の資源が足りません (必要 40 / 保有 4.4) / insufficient stockpile";
        let s = scrub_debug(&world, raw);
        assert!(!s.contains("国 1") && !s.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c)), "{s}");
        set_active(Lang::Ja, &std::sync::Arc::default());
    }

    #[test]
    fn english_decision_reasons_have_no_japanese_leak() {
        use crate::ui::loc::{set_active, Lang};
        struct ResetLang;
        impl Drop for ResetLang {
            fn drop(&mut self) {
                set_active(Lang::Ja, &std::sync::Arc::default());
            }
        }
        set_active(Lang::En, &std::sync::Arc::default());
        let _reset = ResetLang;
        let world = prototype();
        let reasons = [
            "決定がありません",
            "陣営がありません",
            "宗主のいる陣営は決定を実行できません",
            "決着がついています",
            "脱落しています",
            "条件を満たしていません (表示されない)",
            "実行済みです (1 回だけ)",
            "あと 12 日は実行できません",
            "条件を満たしていません",
        ];
        for raw in reasons {
            let blocked = decision_block_text(&world, RealmId(1), &[], raw);
            let err = command_error_text(&world, &CommandError::DecisionUnavailable { decision: "d".into(), reason: raw.into() });
            for out in [blocked, err] {
                assert!(
                    !out.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c)),
                    "`{raw}` -> `{out}`"
                );
            }
        }
        assert_eq!(decision_block_text(&world, RealmId(1), &[], "あと 12 日は実行できません"), "Available in 12 days");
    }

    #[test]
    fn command_errors_are_shown_in_plain_japanese_with_the_resource_name() {
        let world = gsg_core::load_from_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype"))
            .expect("assets/prototype を読み込めること");
        let need: Fixed = "40".parse().unwrap();
        let have: Fixed = "4.4".parse().unwrap();
        let e = CommandError::InsufficientStockpile { realm: RealmId(1), need, have };
        // コア側の Display は内部 ID と英語を含む (変えない)。画面用の文言には出ない。
        assert!(e.to_string().contains("insufficient stockpile"));
        let text = command_error_text(&world, &e);
        assert_eq!(text, "物資が足りません (必要 40.0 / 現在 4.4)");
        assert!(!text.contains("国 1") && !text.contains("insufficient"));
        let e = CommandError::InsufficientResource { realm: RealmId(1), resource: "no_such".into(), need, have };
        let text = command_error_text(&world, &e);
        assert_eq!(text, "資源が足りません (必要 40.0 / 現在 4.4)");
        let e = CommandError::UnknownRealm(RealmId(7));
        let text = command_error_text(&world, &e);
        assert!(!text.contains("unknown") && !text.contains("国 7") && text.starts_with("その陣営"), "{text}");
    }
}
