//! M7c-2: シナリオが宣言した数値の一覧・内訳カード・修正値の理由の流れのテスト。
//!
//! 試作シナリオを一時フォルダへ写し、`testdata/stats_demo` のデータと文言を重ねて使う (`assets/` は書き換えない)。
use std::path::Path;

use super::landmark_tests::{card_rect, card_visible, copy_dir, find_text, frame_sized, tap, COMPACT, DESKTOP};
use super::*;
use crate::tests::TestTempDir;
use crate::ui::breakdown::{self, BreakdownState, BreakdownTarget};
use crate::ui::inspect::{self, InspectPage, Line, RowView, Tone};
use crate::ui::loc::{self, Lang};
use gsg_core::script::ScopeKey;
use gsg_core::{ModifierKind, ResourceId, StateId};

struct Fx {
    app: GsgApp,
    _dir: TestTempDir,
    capital: ProvinceId,
    state: StateId,
}

fn fixture(name: &str) -> Fx {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (src, demo) = (root.join("../../assets/prototype"), root.join("testdata/stats_demo"));
    let dir = TestTempDir::new(&format!("gsg_stats_{name}"));
    copy_dir(&src.join("data"), &dir.join("data"));
    copy_dir(&src.join("map"), &dir.join("map"));
    copy_dir(&demo.join("data"), &dir.join("data"));
    std::fs::create_dir_all(dir.join("loc")).unwrap();
    std::fs::copy(demo.join("loc/ja.json"), dir.join("loc/ja.json")).unwrap();
    let mut app = crate::tests::make_test_app();
    app.world = gsg_core::load_from_dir(&dir).unwrap_or_else(|e| panic!("{e}"));
    app.assets_dir = Some(dir.0.clone());
    app.phase = Phase::NationSelect;
    app.saves_dir = fresh_dir(name);
    app.reload_loc_table(false);
    let player = realm(&app, "EJP");
    app.begin_match(Some(player));
    let capital = app
        .world
        .provinces
        .iter()
        .find(|p| p.controller == Some(player) && app.world.province_has_tag(p.id, "capital"))
        .unwrap()
        .id;
    let state = app.world.province(capital).unwrap().state_id.unwrap();
    app.selected = capital;
    app.selection.clear();
    Fx { app, _dir: dir, capital, state }
}

/// 東日本を戦争に入れて `days` 日進める (AI の行動は関係ないので観戦の外の陣営だけ動く)。
fn wage_war(fx: &mut Fx, days: u64) {
    let (a, b) = (realm(&fx.app, "EJP"), realm(&fx.app, "CJP"));
    fx.app.apply_sim(SimCommand::DeclareWar { a, b }).unwrap();
    for _ in 0..days * 24 {
        fx.app.world.step();
    }
    assert!(fx.app.world.at_war(a, b));
}

fn rows(lines: &[Line]) -> Vec<&RowView> {
    lines
        .iter()
        .filter_map(|l| match l {
            Line::Row(r) => Some(r),
            _ => None,
        })
        .collect()
}

fn construction(fx: &Fx) -> BreakdownState {
    let id = fx.app.world.modifiers().stat_index("construction_speed").unwrap();
    BreakdownState::new(BreakdownTarget::stat(&fx.app.world, id, ScopeKey::State(fx.state)))
}

#[test]
fn province_panel_opens_the_list_then_the_breakdown_with_the_reason() {
    for size in [DESKTOP, COMPACT] {
        let ctx = egui::Context::default();
        crate::ui::theme::apply(&ctx);
        let mut fx = fixture(if size == COMPACT { "flow_compact" } else { "flow" });
        // 50 日の戦争で厭戦度 25: (1 + 0.1) × (1 - 0.15) = 0.935。
        wage_war(&mut fx, 50);
        let mut t = 1.0;
        frame_sized(&ctx, &mut fx.app, size, vec![], t);
        let row = find_text(&ctx, &mut fx.app, size, "3 項目", &mut t);
        let panel = ctx.memory(|m| m.area_rect(hud::province_panel_id())).unwrap();
        assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(panel), "{size:?}: 県パネル {panel:?} がはみ出している");
        tap(&ctx, &mut fx.app, size, row, &mut t);
        assert_eq!(fx.app.inspect.current(), Some(&InspectPage::Stats { province: fx.capital }));

        let row = find_text(&ctx, &mut fx.app, size, "建設速度", &mut t);
        tap(&ctx, &mut fx.app, size, row, &mut t);
        assert_eq!(fx.app.inspect.current(), Some(&InspectPage::Breakdown(construction(&fx))));
        for text in ["厭戦", "-15%", "戦時経済", "+10pt", "94%"] {
            find_text(&ctx, &mut fx.app, size, text, &mut t);
        }
        assert!(card_visible(&ctx));
        assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(card_rect(&ctx)));

        let row = find_text(&ctx, &mut fx.app, size, "厭戦", &mut t);
        tap(&ctx, &mut fx.app, size, row, &mut t);
        assert!(matches!(fx.app.inspect.current(), Some(InspectPage::Source { modifier, .. }) if modifier == "war_exhausted"));
        find_text(&ctx, &mut fx.app, size, "長引く戦争で", &mut t);
    }
}

#[test]
fn the_list_shows_displayable_stats_and_developer_mode_shows_all() {
    let mut fx = fixture("list");
    loc::set_active(Lang::Ja, &fx.app.loc_table);
    wage_war(&mut fx, 50);
    let view = breakdown::stats_view(&fx.app.world, fx.capital, UiMode::Player);
    let names: Vec<_> = rows(&view.body).iter().map(|r| r.name.clone()).collect();
    assert_eq!(names, ["研究力", "建設速度", "修理費"], "支配国 → ステート → 県の順");
    assert_eq!(rows(&view.body)[1].tone, Tone::Bad, "基礎値より下がった");
    let dev = breakdown::stats_view(&fx.app.world, fx.capital, UiMode::Developer);
    assert_eq!(rows(&dev.body).len(), 4, "display の無い unrest も出る");
    // 県でない場所 (番号 0) には出さない。
    assert!(breakdown::province_stats(&fx.app.world, ProvinceId(0), UiMode::Developer).is_empty());

    // 内訳の行と、理由の文。費用の数値は、下がると有利。
    let state = construction(&fx);
    let view = breakdown::build_view(&fx.app.world, state, UiMode::Player);
    let r = rows(&view.body);
    assert_eq!(r.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["戦時経済", "厭戦"]);
    assert_eq!(r[1].sub.as_deref(), Some("国家 ・ 条件を満たしている間"));
    assert_eq!((r[0].tone, r[1].tone), (Tone::Good, Tone::Bad));
    let Some(InspectPage::Source { modifier, source, .. }) = r[1].go.clone() else { panic!() };
    let page = breakdown::source_view(&fx.app.world, state, &modifier, &source, UiMode::Player);
    let effects = rows(&page.body);
    assert_eq!(effects.iter().map(|r| (r.name.as_str(), r.value.as_str())).collect::<Vec<_>>(), [("建設速度", "-15%"), ("研究力", "-10%")]);
    assert!(effects[0].go.is_none() && effects[1].go.is_some());
    let dev = breakdown::source_view(&fx.app.world, state, &modifier, &source, UiMode::Developer);
    assert!(dev.body.iter().any(|l| matches!(l, Line::Text { text, .. } if text == "when: realm.war_weariness >= 20")));
}

#[test]
fn province_income_and_defense_include_the_place_modifiers() {
    let fx = fixture("place");
    loc::set_active(Lang::Ja, &fx.app.loc_table);
    let (ejp, cjp) = (realm(&fx.app, "EJP"), realm(&fx.app, "CJP"));
    let w = &fx.app.world;
    // 県の産出 0.15 + 古城 0.5。カードの下から、支配国の収入へ進める。
    let income = BreakdownState::new(BreakdownTarget::province_income(ejp, fx.capital, ResourceId::MAIN));
    let view = breakdown::build_view(w, income, UiMode::Player);
    assert_eq!(rows(&view.body).iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["古城"]);
    let to_realm = rows(&view.foot)[0].go.clone();
    assert_eq!(to_realm, Some(InspectPage::Breakdown(BreakdownState::new(BreakdownTarget::income(ejp, ResourceId::MAIN)))));
    let realm_view = breakdown::build_view(w, BreakdownState::new(BreakdownTarget::income(ejp, ResourceId::MAIN)), UiMode::Player);
    let place = rows(&realm_view.body).into_iter().find(|r| r.name == "場所ごとの補正").expect("県の補正が 1 行で出る");
    assert_eq!((place.value.as_str(), place.go.is_none()), ("+0.5", true));

    // 攻撃の見通しから開く防御の内訳は、攻める先の県の修正値を含む。攻め側の防御には含めない。
    let state = breakdown::outlook_state(w, cjp, Some(ejp), fx.capital);
    assert_eq!((state.target.kind, state.target.realm), (ModifierKind::UnitDefense, ejp));
    let view = breakdown::build_view(w, state, UiMode::Player);
    assert_eq!(rows(&view.body).iter().map(|r| (r.name.as_str(), r.value.as_str())).collect::<Vec<_>>(), [("古城", "+30%")]);
    let peer = view.switchers[0].iter().find(|t| !t.active).unwrap();
    let other = inspect::build(w, &peer.page, UiMode::Player);
    assert!(rows(&other.body).is_empty());
}

/// 式で強さが決まる陣営の修正値は、期限切れの日には保持した値がもう無い。それでも、不利な修正値が消えた知らせを
/// 赤 (不利な知らせ) にせず、有利な修正値が消えた知らせは赤にする。
#[test]
fn expiry_notices_of_expression_modifiers_are_coloured_by_what_was_lost() {
    for (name, strength, bad) in [("slump", "-0.1 - realm.land_count / 1000", true), ("boom", "0.1 + realm.land_count / 1000", false)] {
        let mut fx = fixture(&format!("expiry_{name}"));
        let dir = fx._dir.join("data");
        let edit = |file: &str, f: &dyn Fn(&mut serde_json::Value)| {
            let path = dir.join(file);
            let mut v = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            f(&mut v);
            std::fs::write(path, v.to_string()).unwrap();
        };
        edit("modifiers.json", &|v| {
            v["modifiers"].as_array_mut().unwrap().push(serde_json::json!(
                { "id": name, "effects": [ { "target": "unit_attack", "mult": strength } ] }
            ));
        });
        edit("events.json", &|v| {
            v["on_actions"]["on_startup"] = serde_json::json!([ { "effect": "add_modifier", "id": name, "days": 2 } ]);
        });
        fx.app.world = gsg_core::load_from_dir(&fx._dir).unwrap_or_else(|e| panic!("{e}"));
        let ejp = realm(&fx.app, "EJP");
        let m = fx.app.world.modifiers().index(name).unwrap();
        assert_eq!(breakdown::is_detrimental(&fx.app.world, &breakdown::current_effects(&fx.app.world, ejp, name)), bad, "{name}: 付いている間");

        fx.app.notices.clear();
        let mut expired = false;
        for _ in 0..3 * 24 {
            let events = fx.app.world.step();
            let removed: Vec<_> = events
                .into_iter()
                .filter(|e| matches!(e, gsg_core::WorldEvent::ModifierRemoved { realm, modifier, expired: true, .. } if *realm == ejp && modifier == name))
                .collect();
            if !removed.is_empty() {
                fx.app.report_tick_events(&removed);
                expired = true;
                break;
            }
        }
        assert!(expired, "{name}: 期限切れになる");
        assert_eq!(fx.app.world.modifier_strengths(m, ScopeKey::Realm(ejp))[0].1, None, "保持した値はもう無い");
        assert_eq!(fx.app.notices.len(), 1);
        assert_eq!(fx.app.notices[0].error, !bad, "{name}: 消えた知らせの色");
    }
}
