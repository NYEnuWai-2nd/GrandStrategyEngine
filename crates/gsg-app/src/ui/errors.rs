//! プレイヤー向けのエラー文言。
//!
//! `gsg-core` の `CommandError` の `Display` は CLI・ログ互換のため `国 1 の資源が足りません (必要 40 / 保有 4.4) /
//! insufficient stockpile` のように内部 ID と英語の併記を含む。画面 (トースト・政策パネル・県パネルの注記) には
//! そのまま出さず、ここで `物資が足りません (必要 40.0 / 現在 4.4)` のような自然な日本語へ整形する
//! (`gsg-core` 側の文言は変えない)。

use gsg_core::{CommandError, Fixed, ProvinceId, RealmId, ResourceId, World};

use super::format_fixed1;

/// 資源の表示名 (添字 0 はシナリオの `labels.resource`、それ以外はカタログの名前)。
pub fn resource_name(world: &World, index: usize) -> String {
    if index == 0 {
        return world.scenario().labels.resource.clone();
    }
    world.catalog.resource(ResourceId(index as u16)).map_or_else(|| "資源".to_string(), |r| r.name.clone())
}

/// `物資が足りません (必要 60.0 / 現在 13.2)`。
pub fn shortage_text(name: &str, need: Fixed, have: Fixed) -> String {
    format!("{name}が足りません (必要 {} / 現在 {})", format_fixed1(need), format_fixed1(have))
}

/// `CommandError` をプレイヤー向けの 1 行にする。内部 ID (`国 1`・`プロヴィンス 3`) と英語の併記は出さない。
pub fn command_error_text(world: &World, e: &CommandError) -> String {
    match e {
        CommandError::InsufficientStockpile { need, have, .. } => shortage_text(&resource_name(world, 0), *need, *have),
        CommandError::InsufficientResource { resource, need, have, .. } => {
            let name = world
                .catalog
                .resource_by_id(resource)
                .and_then(|r| world.catalog.resource(r))
                .map_or_else(|| "資源".to_string(), |r| r.name.clone());
            shortage_text(&name, *need, *have)
        }
        CommandError::BattleInProgress(_) => "戦闘中のため編成できません".to_string(),
        CommandError::ProvinceNotOwned { .. } => "占領地では編成できません".to_string(),
        CommandError::RecruitDisabled => "このシナリオでは部隊を編成できません".to_string(),
        CommandError::Truce { until_day, .. } => {
            let days = until_day.saturating_sub(world.clock().day_index());
            format!("停戦中のため宣戦布告できません（あと {days} 日）")
        }
        CommandError::PeaceProposalPending { .. } => "すでに講和を提案しています".to_string(),
        CommandError::NotAtWar { .. } => "戦争中ではありません".to_string(),
        CommandError::NoPeaceProposal { .. } => "講和の提案はありません（期限切れかもしれません）".to_string(),
        CommandError::DecisionUnavailable { reason, .. } => scrub_debug(world, reason),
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
    let text = replace_ids(&text[..cut], "国 ", |n| {
        world.realm(RealmId(n)).map_or_else(|| "その陣営".to_string(), |r| r.name.clone())
    });
    let text = replace_ids(&text, "プロヴィンス ", |n| {
        world.province(ProvinceId(n)).map_or_else(|| "その地点".to_string(), |p| p.name.clone())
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
