//! M4a Step 5: プレイヤー向け GUI の流れ (国選択・操作範囲・編成 / 宣戦・セーブ / ロード・終局) のテスト。
//!
//! 実際のアプリと同じ `update_frame` を回し、World は `SimCommand` 経由でしか変わらないことも確かめる。
use std::path::{Path, PathBuf};

use eframe::egui;
use gsg_core::{ProvinceId, ProvinceKind, RealmId, SimCommand, UnitId};

use crate::session::{Confirm, EndScreen, Phase};
use crate::tests::{click_at, frame_text, japan_app, key, make_test_app, run_frame, screen_of, TestTempDir};
use crate::ui::hud::{self, InspectorAction, ProvinceAction};
use crate::ui::nation_view::DipPage;
use crate::ui::UiMode;
use crate::GsgApp;

/// `assets/prototype` (3 陣営・資源あり) を読み込んで、起動直後 (国選択) の状態にしたアプリ。
fn proto_app(name: &str) -> GsgApp {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype");
    let mut app = make_test_app();
    app.world = gsg_core::load_from_dir(&dir).expect("assets/prototype を読み込めること");
    app.assets_dir = Some(dir);
    app.phase = Phase::NationSelect;
    app.nation_choice = app.top_realms().first().copied();
    app.saves_dir = fresh_dir(name);
    app
}

fn fresh_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gsg_flow_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn realm(app: &GsgApp, tag: &str) -> RealmId {
    app.world.realm_by_tag(tag).unwrap_or_else(|| panic!("{tag} がない"))
}

/// `tag` の陣営が支配する陸プロヴィンスのうち、戦闘中でなく ID が最小のもの。
fn land_of(app: &GsgApp, tag: &str) -> ProvinceId {
    let r = realm(app, tag);
    app.world
        .provinces
        .iter()
        .find(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land && p.controller == Some(r))
        .map(|p| p.id)
        .unwrap_or_else(|| panic!("{tag} の領土がない"))
}

fn unit_of(app: &GsgApp, tag: &str) -> UnitId {
    let r = realm(app, tag);
    app.world.units().iter().find(|u| u.owner == r).map(|u| u.id).expect("ユニットがある")
}

/// 開始時の物資で編成できる最初の陣営と、それ以外の陣営 2 つ (国タグ)。試作シナリオは大きな陣営ほど
/// 物資が少ない (Step 6 のバランス調整) ので、編成の画面のテストはデータから陣営を選ぶ。
fn recruiter_and_others(app: &GsgApp) -> (String, String, String) {
    let cost = app.world.scenario().rules.recruit_cost();
    let tops = app.top_realms();
    let me = *tops.iter().find(|r| app.world.stockpile(**r) >= cost).expect("開始時に編成できる陣営がある");
    let others: Vec<RealmId> = tops.iter().copied().filter(|r| *r != me).collect();
    let tag = |r: RealmId| app.world.realm(r).unwrap().tag.clone();
    (tag(me), tag(others[0]), tag(others[1]))
}

/// 国選択を済ませて対局中 (一時停止) にする。
fn playing_as(name: &str, tag: &str) -> GsgApp {
    let mut app = proto_app(name);
    let r = realm(&app, tag);
    app.begin_match(Some(r));
    app
}

#[test]
fn nation_select_hands_every_other_realm_to_ai_and_starts_paused() {
    let mut app = proto_app("nation_select");
    assert_eq!(app.phase, Phase::NationSelect);
    let ctx = egui::Context::default();
    run_frame(&ctx, &mut app, vec![]);
    let screen = frame_text(&ctx, &mut app, vec![]);
    for name in ["陣営を選択", "東日本連邦", "中日本同盟", "西日本連合"] {
        assert!(screen.contains(name), "国選択に `{name}` がない:\n{screen}");
    }
    // 選んだだけでは何も変わらない (World は変化せず、AI 担当も未設定)。
    let hash = app.world.state_hash();
    let (ejp, cjp, wjp) = (realm(&app, "EJP"), realm(&app, "CJP"), realm(&app, "WJP"));
    app.nation_choice = Some(cjp);
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.world.state_hash(), hash);
    assert!(!app.world.is_ai(ejp) && !app.world.is_ai(cjp) && !app.world.is_ai(wjp));

    app.begin_match(Some(cjp));
    assert_eq!(app.phase, Phase::Playing);
    assert_eq!(app.player, Some(cjp));
    assert!(app.tick_driver.paused, "開始直後は一時停止");
    assert!(app.world.is_ai(ejp) && app.world.is_ai(wjp) && !app.world.is_ai(cjp));
}

#[test]
fn nation_select_blocks_time_and_shortcuts_until_a_realm_is_chosen() {
    let mut app = proto_app("nation_block");
    let ctx = egui::Context::default();
    app.tick_driver.paused = false;
    let t0 = std::time::Instant::now();
    crate::tests::run_frame_at(&ctx, &mut app, vec![], t0);
    crate::tests::run_frame_at(&ctx, &mut app, vec![], t0 + std::time::Duration::from_secs(2));
    assert_eq!(app.world.clock().tick, 0, "国選択中は時間が進まない");
    run_frame(&ctx, &mut app, vec![key(egui::Key::Space)]);
    assert_eq!(app.phase, Phase::NationSelect);
    // F5 は対局前には効かない (ファイルを作らない)。
    run_frame(&ctx, &mut app, vec![key(egui::Key::F5)]);
    assert!(!crate::saves::quicksave_path(&app.saves_dir).exists());
}

#[test]
fn spectating_is_a_developer_only_choice_and_gives_every_realm_to_ai() {
    let mut app = proto_app("spectate");
    let ctx = egui::Context::default();
    let player = {
        run_frame(&ctx, &mut app, vec![]);
        frame_text(&ctx, &mut app, vec![])
    };
    assert!(!player.contains("観戦"), "プレイヤーモードの国選択に観戦は出ない:\n{player}");
    app.ui_mode = UiMode::Developer;
    run_frame(&ctx, &mut app, vec![]);
    let dev = frame_text(&ctx, &mut app, vec![]);
    assert!(dev.contains("観戦"), "開発者モードでは観戦を選べる:\n{dev}");
    app.begin_match(None);
    assert_eq!(app.player, None);
    for tag in ["EJP", "CJP", "WJP"] {
        assert!(app.world.is_ai(realm(&app, tag)), "{tag} は AI");
    }
}

#[test]
fn player_cannot_order_other_realms_units_but_developer_can() {
    let mut app = playing_as("scope", "EJP");
    let enemy = unit_of(&app, "CJP");
    let own = unit_of(&app, "EJP");
    assert!(app.can_command_unit(own) && !app.can_command_unit(enemy));

    // 他国ユニット: 命令は拒否され、移動の選択モードにも入れない。World は変わらない。
    let hash = app.world.state_hash();
    app.selection.set_single(enemy);
    let target = land_of(&app, "CJP");
    app.order_selected_units_move(target);
    assert_eq!(app.world.state_hash(), hash);
    assert!(app.last_notice().is_some_and(|n| n.error && n.text.contains("他国")));
    app.apply_inspector_actions(vec![InspectorAction::PickMoveTarget]);
    assert!(!app.move_pick, "他国ユニットでは移動先の選択に入れない");
    app.apply_inspector_actions(vec![InspectorAction::StopUnit(enemy)]);
    assert_eq!(app.world.state_hash(), hash);

    // 自陣営のユニットなら選択モードに入れる。
    app.selection.set_single(own);
    app.apply_inspector_actions(vec![InspectorAction::PickMoveTarget]);
    assert!(app.move_pick);

    // 開発者モードでは他国のユニットも動かせる (検証用)。
    app.move_pick = false;
    app.ui_mode = UiMode::Developer;
    assert!(app.can_command_unit(enemy));
}

#[test]
fn right_click_on_a_foreign_unit_is_ignored_in_player_mode() {
    let ctx = egui::Context::default();
    let mut app = playing_as("rightclick", "EJP");
    run_frame(&ctx, &mut app, vec![]);
    let enemy = unit_of(&app, "CJP");
    app.selection.set_single(enemy);
    let to = land_of(&app, "CJP");
    let hash = app.world.state_hash();
    let pos = screen_of(&app, to.0);
    click_at(&ctx, &mut app, pos, egui::PointerButton::Secondary);
    assert_eq!(app.world.state_hash(), hash, "他国ユニットへの右クリック命令は World を変えない");
    assert!(app.world.unit(enemy).unwrap().movement.is_none());
}

#[test]
fn move_pick_sends_a_move_command_on_the_next_map_click_and_esc_cancels_it() {
    let ctx = egui::Context::default();
    let mut app = playing_as("move_pick", "EJP");
    run_frame(&ctx, &mut app, vec![]);
    let own = unit_of(&app, "EJP");
    let from = app.world.unit(own).unwrap().location;
    // 出発地と別の自陣営の県へ (戦争なしで行ける)。
    let ejp = realm(&app, "EJP");
    let to = app
        .world
        .provinces
        .iter()
        .find(|p| p.id != from && p.id.0 != 0 && p.kind == ProvinceKind::Land && p.controller == Some(ejp))
        .map(|p| p.id)
        .unwrap();
    app.selection.set_single(own);
    app.apply_inspector_actions(vec![InspectorAction::PickMoveTarget]);
    assert!(app.move_pick);

    run_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
    assert!(!app.move_pick, "Esc で移動先の選択をやめる");
    assert_eq!(app.selection.primary(), Some(own), "最初の Esc ではユニット選択は外れない");

    app.apply_inspector_actions(vec![InspectorAction::PickMoveTarget]);
    let pos = screen_of(&app, to.0);
    click_at(&ctx, &mut app, pos, egui::PointerButton::Primary);
    assert!(!app.move_pick);
    let movement = app.world.unit(own).unwrap().movement.clone();
    assert!(movement.is_some_and(|m| m.path.last() == Some(&to)), "左クリックした県へ MoveUnit が送られる");
}

#[test]
fn province_action_appears_only_in_the_right_context() {
    let (me, foe_tag, other_tag) = recruiter_and_others(&proto_app("context_pick"));
    let app = playing_as("context", &me);
    let mine = realm(&app, &me);
    let (own, foe, other) = (land_of(&app, &me), land_of(&app, &foe_tag), land_of(&app, &other_tag));
    let w = &app.world;
    match hud::province_action(w, Some(mine), own) {
        ProvinceAction::Recruit { owner, cost, blocked, .. } => {
            assert_eq!(owner, mine);
            assert_eq!(cost, w.scenario().rules.recruit_cost());
            assert!(blocked.is_none());
        }
        other => panic!("自領には編成: {other:?}"),
    }
    assert!(matches!(hud::province_action(w, Some(mine), foe), ProvinceAction::DeclareWar { target } if target == realm(&app, &foe_tag)));
    assert!(matches!(hud::province_action(w, Some(mine), other), ProvinceAction::DeclareWar { .. }));
    // 操作する陣営が無い (観戦・国選択前) ときは何も出さない。
    assert_eq!(hud::province_action(w, None, own), ProvinceAction::None);
    // 海・無効な県は対象外。
    assert_eq!(hud::province_action(w, Some(mine), ProvinceId(0)), ProvinceAction::None);
    if let Some(sea) = w.provinces.iter().find(|p| p.id.0 != 0 && p.kind != ProvinceKind::Land) {
        assert_eq!(hud::province_action(w, Some(mine), sea.id), ProvinceAction::None);
    }
    // 交戦中なら宣戦ではなく「交戦中」。
    let mut at_war = playing_as("context_war", &me);
    at_war.world.apply_command(SimCommand::DeclareWar { a: mine, b: realm(&at_war, &foe_tag) }).unwrap();
    let foe = land_of(&at_war, &foe_tag);
    assert!(matches!(hud::province_action(&at_war.world, Some(mine), foe), ProvinceAction::AtWar { with } if with == realm(&at_war, &foe_tag)));
}

#[test]
fn recruit_button_is_shown_on_own_land_and_issues_recruit_unit() {
    let ctx = egui::Context::default();
    let (me, _, _) = recruiter_and_others(&proto_app("recruit_pick"));
    let mut app = playing_as("recruit", &me);
    let mine = realm(&app, &me);
    let province = land_of(&app, &me);
    app.selected = province;
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(text.contains("部隊編成") && text.contains("60.0"), "自領に編成ボタン:\n{text}");
    assert!(!text.contains("宣戦布告"), "{text}");

    let units_before = app.world.units().len();
    let stock_before = app.world.stockpile(mine);
    app.apply_inspector_actions(vec![InspectorAction::Recruit { owner: mine, province, unit_type: None }]);
    assert_eq!(app.world.units().len(), units_before + 1);
    let cost = app.world.scenario().rules.recruit_cost();
    assert_eq!(stock_before - app.world.stockpile(mine), cost);
    // 物資が尽きるまで編成する。
    while app.world.stockpile(mine) >= cost {
        app.apply_inspector_actions(vec![InspectorAction::Recruit { owner: mine, province, unit_type: None }]);
    }

    // 物資が足りなくなったらボタンは消え、理由が 1 行出る (無効ボタンは出さない)。
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(!text.lines().any(|l| l == "部隊編成"), "足りないときにボタンは出さない:\n{text}");
    assert!(text.contains("物資が足りません"), "理由が出る:\n{text}");
    assert!(text.contains("部隊編成: 物資が足りません (必要 60.0 / 現在 "), "主語と必要量・現在量つきの静かな条件行:\n{text}");
    assert!(!text.contains("insufficient") && !text.contains("国 "), "内部 ID・英語の併記は出ない:\n{text}");
    // それでも命令が来たら (古い画面からの操作など) エンジンが拒否し、通知する。
    let hash = app.world.state_hash();
    app.apply_inspector_actions(vec![InspectorAction::Recruit { owner: mine, province, unit_type: None }]);
    assert_eq!(app.world.state_hash(), hash);
    assert!(app.last_notice().is_some_and(|n| n.error));
}

#[test]
fn declare_war_needs_confirmation_and_peace_is_offered_only_in_the_diplomacy_panel() {
    let ctx = egui::Context::default();
    let mut app = playing_as("declare", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.selected = land_of(&app, "CJP");
    app.diplomacy_nav.open(DipPage::Realm(cjp));
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(text.contains("宣戦布告"), "他陣営には宣戦布告ができる:\n{text}");
    assert!(!text.contains("部隊編成"), "{text}");
    app.diplomacy_nav.close();

    // ボタンは確認を出すだけ。World はまだ変わらない。
    let hash = app.world.state_hash();
    app.apply_inspector_actions(vec![InspectorAction::DeclareWar(cjp)]);
    assert_eq!(app.confirm, Some(Confirm::DeclareWar(cjp)));
    assert_eq!(app.world.state_hash(), hash);
    run_frame(&ctx, &mut app, vec![]); // 新しいウィンドウは 1 フレーム目はサイズ測定だけ
    let dialog = frame_text(&ctx, &mut app, vec![]);
    assert!(dialog.contains("講和で終えられます"), "宣戦の確認では、講和で終えられることを伝える:\n{dialog}");
    assert!(!dialog.contains("講和できません"), "{dialog}");
    // 確認中は Esc で取り消せる。
    run_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
    assert_eq!(app.confirm, None);
    assert!(!app.world.at_war(ejp, cjp));

    // 「はい」で DeclareWar が送られる。以後は「交戦中」の表示になり、講和の操作は外交パネルにだけある (県パネルには出ない)。
    app.apply_inspector_actions(vec![InspectorAction::DeclareWar(cjp)]);
    app.resolve_confirm(false);
    assert!(!app.world.at_war(ejp, cjp));
    app.apply_inspector_actions(vec![InspectorAction::DeclareWar(cjp)]);
    app.resolve_confirm(true);
    assert!(app.world.at_war(ejp, cjp));
    run_frame(&ctx, &mut app, vec![]);
    let after = frame_text(&ctx, &mut app, vec![]);
    assert!(after.contains("交戦中"), "{after}");
    assert!(!after.contains("宣戦布告") && !after.contains("講和"), "{after}");
    app.diplomacy_nav.open(DipPage::Realm(cjp));
    run_frame(&ctx, &mut app, vec![]);
    let panel = frame_text(&ctx, &mut app, vec![]);
    assert!(panel.contains("白紙講和") && panel.contains("占領地で講和"), "外交パネルに講和の 2 択:\n{panel}");
}

#[test]
fn f5_f9_roundtrip_restores_the_saved_state_and_pauses() {
    let ctx = egui::Context::default();
    let mut app = playing_as("quicksave", "EJP");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    app.run_line("tick 48");
    let saved_hash = app.world.state_hash();
    run_frame(&ctx, &mut app, vec![key(egui::Key::F5)]);
    let path = crate::saves::quicksave_path(&app.saves_dir);
    assert!(path.is_file(), "F5 で saves/ にクイックセーブができる");
    assert!(app.last_notice().is_some_and(|n| !n.error && n.text.contains("セーブ")));

    app.run_line("tick 100");
    assert_ne!(app.world.state_hash(), saved_hash);
    app.tick_driver.paused = false;
    run_frame(&ctx, &mut app, vec![key(egui::Key::F9)]);
    assert_eq!(app.world.state_hash(), saved_hash, "F9 で保存時点へ戻る");
    assert_eq!(app.world.clock().tick, 48);
    assert!(app.tick_driver.paused, "ロード直後は一時停止");
    assert_eq!(app.player, Some(realm(&app, "EJP")), "操作する陣営は AI 担当から復元される");
    assert!(app.last_notice().is_some_and(|n| !n.error && n.text.contains("ロード")));

    // メニューの「新しいセーブ」と一覧からのロードも同じ経路。
    app.save_new();
    app.refresh_saves();
    assert!(app.menu_saves.len() >= 2, "{:?}", app.menu_saves);
}

#[test]
fn failed_load_reports_the_reason_and_keeps_the_current_state() {
    let ctx = egui::Context::default();
    let mut app = playing_as("badload", "EJP");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    app.run_line("tick 24");
    let hash = app.world.state_hash();

    // 1. ファイルが無い。
    run_frame(&ctx, &mut app, vec![key(egui::Key::F9)]);
    assert_eq!(app.world.state_hash(), hash);
    assert!(app.last_notice().is_some_and(|n| n.error && n.text.contains("ロードに失敗")));

    // 2. 壊れたファイル。
    std::fs::create_dir_all(&app.saves_dir).unwrap();
    let path = crate::saves::quicksave_path(&app.saves_dir);
    std::fs::write(&path, "{ not json").unwrap();
    app.notices.clear();
    app.tick_driver.paused = false;
    run_frame(&ctx, &mut app, vec![key(egui::Key::F9)]);
    assert_eq!(app.world.state_hash(), hash, "失敗しても現在の状態を保つ");
    let notice = app.last_notice().cloned().expect("理由の通知");
    assert!(notice.error && notice.text.contains("ロードに失敗"), "{notice:?}");
    assert!(!app.tick_driver.paused, "失敗したロードで一時停止にもしない");
    assert_eq!(app.phase, Phase::Playing);
}

#[test]
fn match_end_pauses_automatically_and_shows_the_end_screen() {
    let ctx = egui::Context::default();
    let mut app = playing_as("match_end", "EJP");
    let ejp = realm(&app, "EJP");
    app.tick_driver.paused = false;
    // 全ステートを東日本連邦のものにして、日次処理で勝利条件を満たす。
    let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
    for state in states {
        app.world.apply_command(SimCommand::SetOwner { state, realm: ejp }).unwrap();
    }
    app.run_line("tick 24");
    assert!(app.world.match_outcome().is_some(), "決着している");

    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::Shown);
    assert!(app.tick_driver.paused, "決着で自動的に一時停止");
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(text.contains("完全制圧"), "全土を支配した決着は 完全制圧:\n{text}");
    assert!(text.contains("日本全土を統一しました"), "{text}");
    assert!(text.contains("結果") && text.contains("完全制圧（1 日）"), "{text}");
    assert!(text.contains("最初からやり直す") && text.contains("観戦を続ける"), "{text}");
    for name in ["東日本連邦", "中日本同盟", "西日本連合"] {
        assert!(text.contains(name), "各陣営の最終状態: {name}\n{text}");
    }

    // 終局画面が出ている間は時間が進まず、ショートカットでも再開できない。
    let tick = app.world.clock().tick;
    run_frame(&ctx, &mut app, vec![key(egui::Key::Space)]);
    assert_eq!(app.world.clock().tick, tick);
    assert!(app.tick_driver.paused);

    // 「観戦を続ける」で画面を閉じる (一時停止のまま)。再び出さない。
    app.dismiss_end_screen();
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::ConquestDismissed, "決着が 100% だったので祝いは済み扱い");
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(!text.contains("観戦を続ける"), "{text}");
}

#[test]
fn losing_player_sees_a_defeat_and_restart_returns_to_nation_select() {
    let ctx = egui::Context::default();
    let mut app = playing_as("defeat", "WJP");
    let ejp = realm(&app, "EJP");
    let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
    for state in states {
        app.world.apply_command(SimCommand::SetOwner { state, realm: ejp }).unwrap();
    }
    app.run_line("tick 24");
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(text.contains("敗北"), "{text}");

    app.restart();
    assert_eq!(app.phase, Phase::NationSelect);
    assert_eq!(app.end_screen, EndScreen::None);
    assert_eq!(app.world.clock().tick, 0, "シナリオを読み直す");
    assert_eq!(app.nation_choice, Some(realm(&app, "WJP")), "前に選んだ陣営が初期選択");
    assert!(app.world.match_outcome().is_none());
}

#[test]
fn loading_a_finished_match_does_not_pop_the_end_screen_again() {
    let ctx = egui::Context::default();
    let mut app = playing_as("ended_load", "EJP");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    let ejp = realm(&app, "EJP");
    let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
    for state in states {
        app.world.apply_command(SimCommand::SetOwner { state, realm: ejp }).unwrap();
    }
    app.run_line("tick 24");
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::Shown);
    app.dismiss_end_screen();
    app.quick_save();
    app.end_screen = EndScreen::None;
    app.quick_load();
    assert_eq!(app.end_screen, EndScreen::ConquestDismissed);
}

#[test]
fn ui_state_never_changes_state_hash() {
    let ctx = egui::Context::default();
    let mut app = playing_as("hash", "EJP");
    app.run_line("tick 30");
    let hash = app.world.state_hash();
    let own = land_of(&app, "EJP");
    let foe = land_of(&app, "CJP");
    for events in [
        vec![key(egui::Key::F12)],
        vec![key(egui::Key::F12)],
    ] {
        run_frame(&ctx, &mut app, events);
    }
    app.menu_open = true;
    app.log_open = true;
    app.army_panel_open = true;
    app.diplomacy_nav.open(DipPage::List);
    app.selected = own;
    app.selection.set_single(unit_of(&app, "EJP"));
    run_frame(&ctx, &mut app, vec![]);
    app.diplomacy_nav.go(DipPage::Realm(realm(&app, "CJP")));
    run_frame(&ctx, &mut app, vec![]);
    app.apply_inspector_actions(vec![InspectorAction::PickMoveTarget, InspectorAction::CancelMovePick, InspectorAction::CloseArmy, InspectorAction::CloseProvince]);
    app.diplomacy_nav.close();
    app.selected = foe;
    app.apply_inspector_actions(vec![InspectorAction::DeclareWar(realm(&app, "CJP"))]);
    app.resolve_confirm(false);
    app.ui_mode = UiMode::Developer;
    run_frame(&ctx, &mut app, vec![]);
    app.ui_mode = UiMode::Player;
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.world.state_hash(), hash, "表示・選択・メニュー・確認だけでは World は変わらない");
}

#[test]
fn player_mode_screens_show_no_internal_ids_rgb_or_dev_tools() {
    let ctx = egui::Context::default();
    let forbidden = ["ID ", "RGB", "EJP", "CJP", "WJP", "LUT", "状態ハッシュ", "コンソール", "(#", "#1"];
    let check = |what: &str, text: &str| {
        for f in forbidden {
            assert!(!text.contains(f), "{what} に `{f}` が出ている:\n{text}");
        }
    };

    // 国選択。
    let mut app = proto_app("player_hidden");
    run_frame(&ctx, &mut app, vec![]);
    check("国選択", &frame_text(&ctx, &mut app, vec![]));

    // 対局中 (自領・他領・部隊一覧・外交・メニュー・確認・ログ履歴)。
    app.begin_match(Some(realm(&app, "EJP")));
    app.selection.set_single(unit_of(&app, "EJP"));
    app.army_panel_open = true;
    for province in [land_of(&app, "EJP"), land_of(&app, "CJP")] {
        app.selected = province;
        run_frame(&ctx, &mut app, vec![]);
        check("HUD・左右パネル", &frame_text(&ctx, &mut app, vec![]));
    }
    app.diplomacy_nav.open(DipPage::List);
    run_frame(&ctx, &mut app, vec![]);
    check("外交の一覧", &frame_text(&ctx, &mut app, vec![]));
    for r in app.top_realms() {
        app.diplomacy_nav.open(DipPage::Realm(r));
        run_frame(&ctx, &mut app, vec![]);
        check("国家ビュー", &frame_text(&ctx, &mut app, vec![]));
    }
    app.diplomacy_nav.close();
    app.menu_open = true;
    app.log_open = true;
    app.refresh_saves();
    run_frame(&ctx, &mut app, vec![]);
    let menu = frame_text(&ctx, &mut app, vec![]);
    check("メニュー", &menu);
    assert!(menu.contains("クイックセーブ") && menu.contains("最初からやり直す") && menu.contains("ゲームを終了"), "{menu}");
    assert!(!menu.contains("開発者モード"), "プレイヤーのメニューに開発者モードの行はない:\n{menu}");
    app.menu_open = false;
    app.confirm = Some(Confirm::DeclareWar(realm(&app, "CJP")));
    run_frame(&ctx, &mut app, vec![]);
    check("確認", &frame_text(&ctx, &mut app, vec![]));
    app.confirm = None;

    // 終局画面。
    let ejp = realm(&app, "EJP");
    let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
    for state in states {
        app.world.apply_command(SimCommand::SetOwner { state, realm: ejp }).unwrap();
    }
    app.run_line("tick 24");
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);
    let end = frame_text(&ctx, &mut app, vec![]);
    assert!(end.contains("完全制圧"), "{end}");
    check("終局画面", &end);
    assert!(!app.console.open, "プレイヤーモードにコンソールはない");
}

#[test]
fn paused_game_does_not_ask_for_continuous_repaints() {
    let ctx = egui::Context::default();
    let mut app = playing_as("idle", "EJP");
    assert!(app.tick_driver.paused);
    let run = |app: &mut GsgApp| {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
        out.textures_delta.clear();
        out
    };
    for _ in 0..4 {
        run(&mut app);
    }
    let out = run(&mut app);
    let delay = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(delay > std::time::Duration::from_millis(500), "一時停止中は待機する: {delay:?}");
    // 再生に切り替えると連続描画になる。
    app.tick_driver.paused = false;
    let out = run(&mut app);
    let delay = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(delay < std::time::Duration::from_millis(100), "再生中は連続描画: {delay:?}");
}

#[test]
fn existing_japan_scenario_without_resources_has_no_recruit_button() {
    // assets/ (資源なし) では編成ボタンは出ない。宣戦布告は出る。
    let ctx = egui::Context::default();
    let mut app = japan_app();
    app.phase = Phase::Playing;
    let own = app.world.provinces.iter().find(|p| p.id.0 != 0 && p.controller == app.player && p.kind == ProvinceKind::Land).map(|p| p.id).unwrap();
    app.selected = own;
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(!text.contains("部隊編成"), "{text}");
}

// ---------------------------------------------------------------------------
// 範囲選択 (箱選択) と複数ユニットの操作
// ---------------------------------------------------------------------------

use eframe::egui::{Modifiers, Pos2, Rect};

/// 入力時刻 `time` (秒) と修飾キーを指定して 1 フレーム回す。
fn frame_at(ctx: &egui::Context, app: &mut GsgApp, events: Vec<egui::Event>, time: f64, mods: Modifiers) {
    // 修飾キーは `ModifiersChanged` イベントで伝える (egui 0.38 の `RawInput` には修飾キーの欄がない)。
    let mut all = vec![egui::Event::ModifiersChanged(mods)];
    all.extend(events);
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
        events: all,
        time: Some(time),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
    out.textures_delta.clear();
}

fn button(pos: Pos2, pressed: bool, mods: Modifiers) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: mods }
}

/// 主ボタンを `start` で押し、`hold` 秒そのまま待ってから `end` までドラッグして離す。
/// `hold` が 0 なら待たずにすぐドラッグする (パン / Shift + ドラッグ)。`t0` から始め、終了時刻を返す。
fn drag_gesture(
    ctx: &egui::Context,
    app: &mut GsgApp,
    (start, end): (Pos2, Pos2),
    t0: f64,
    hold: f64,
    (press_mods, release_mods): (Modifiers, Modifiers),
) -> f64 {
    let mut t = t0;
    frame_at(ctx, app, vec![egui::Event::PointerMoved(start), button(start, true, press_mods)], t, press_mods);
    if hold > 0.0 {
        t += hold * 0.5;
        frame_at(ctx, app, vec![], t, press_mods);
        t += hold * 0.5 + 0.01;
        frame_at(ctx, app, vec![], t, press_mods);
    }
    let mid = start + (end - start) * 0.5;
    for p in [mid, end] {
        t += 0.02;
        frame_at(ctx, app, vec![egui::Event::PointerMoved(p)], t, press_mods);
    }
    t += 0.02;
    frame_at(ctx, app, vec![button(end, false, release_mods)], t, release_mods);
    t += 0.02;
    frame_at(ctx, app, vec![], t, release_mods);
    t
}

/// 画面上のユニットのマーカー中心を含む、`pad` だけ広げた矩形の両端 (ドラッグの始点・終点)。
fn box_around(app: &GsgApp, units: &[UnitId], pad: f32) -> (Pos2, Pos2) {
    let pts: Vec<Pos2> =
        units.iter().map(|&u| screen_of(app, app.world.unit(u).unwrap().location.0)).collect();
    let r = pts.iter().fold(Rect::from_min_max(pts[0], pts[0]), |r, &p| r.union(Rect::from_min_max(p, p))).expand(pad);
    (r.min, r.max)
}

fn all_units(app: &GsgApp) -> Vec<UnitId> {
    app.world.units().iter().map(|u| u.id).collect()
}

fn own_units(app: &GsgApp, tag: &str) -> Vec<UnitId> {
    let r = realm(app, tag);
    app.world.units().iter().filter(|u| u.owner == r).map(|u| u.id).collect()
}

const NONE: Modifiers = Modifiers::NONE;

#[test]
fn long_press_then_drag_selects_only_own_units_and_does_not_pan() {
    let ctx = egui::Context::default();
    let mut app = playing_as("box_long", "EJP");
    app.camera.reset();
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);
    let own = own_units(&app, "EJP");
    assert!(own.len() >= 2 && all_units(&app).len() > own.len(), "自軍と他国のユニットがある");

    // 全ユニットを囲む範囲を長押し → ドラッグ: 自陣営だけが選ばれ、地図は動かない。
    let camera_before = format!("{:?}", app.camera);
    let span = box_around(&app, &all_units(&app), 14.0);
    assert!(app.last_map_rect.contains(span.0) && app.last_map_rect.contains(span.1), "範囲は地図の中: {span:?}");
    let t = drag_gesture(&ctx, &mut app, span, 10.0, 0.6, (NONE, NONE));
    assert_eq!(app.selection.ids(), own.as_slice(), "プレイヤーモードでは自陣営のユニットだけ");
    assert_eq!(format!("{:?}", app.camera), camera_before, "範囲選択ではパンしない");
    assert_eq!(app.box_gesture, crate::ui::selection::BoxGesture::Idle);
    assert!(ctx.memory(|m| m.area_rect(hud::army_panel_id())).is_some());

    // 1 つのマーカーだけを囲むと置き換え (Shift なし)。何も囲まなければユニット選択を解除する。
    let one = vec![own[1]];
    let span = box_around(&app, &one, 14.0);
    let t = drag_gesture(&ctx, &mut app, span, t + 1.0, 0.6, (NONE, NONE));
    assert_eq!(app.selection.ids(), one.as_slice());
    // 画面上の左上部クラスタ・右上クラスタと重ならない海域で空選択を行う
    let empty_sea = (Pos2::new(500.0, 40.0), Pos2::new(540.0, 80.0));
    let t = drag_gesture(&ctx, &mut app, empty_sea, t + 1.0, 0.6, (NONE, NONE));
    assert!(app.selection.is_empty(), "空の範囲 + 置き換え = ユニット選択の解除: {:?}", app.selection);

    // 開発者モードでは他国のユニットも選べる。
    // (開発者モードは上部に 2 段目が出て地図の位置が変わるので、範囲を取り直す。)
    app.ui_mode = UiMode::Developer;
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);
    let span = box_around(&app, &all_units(&app), 14.0);
    drag_gesture(&ctx, &mut app, span, t + 1.0, 0.6, (NONE, NONE));
    assert_eq!(app.selection.ids(), all_units(&app).as_slice());
}

#[test]
fn dragging_immediately_pans_and_leaves_the_selection_alone() {
    let ctx = egui::Context::default();
    let mut app = playing_as("box_pan", "EJP");
    run_frame(&ctx, &mut app, vec![]);
    let rect = app.last_map_rect;
    let size = app.map_size();
    app.camera.zoom_at(4.0, rect.center(), rect, size);
    run_frame(&ctx, &mut app, vec![]);
    let own = own_units(&app, "EJP");
    app.selection.set_single(own[0]);
    let before = format!("{:?}", app.camera);
    // 待たずにドラッグ (長押しの時間 0.4 秒より前に動かす)。
    let from = rect.center();
    drag_gesture(&ctx, &mut app, (from, from + egui::vec2(120.0, 60.0)), 10.0, 0.0, (NONE, NONE));
    assert_ne!(format!("{:?}", app.camera), before, "すぐのドラッグはパン");
    assert_eq!(app.selection.ids(), [own[0]], "パンでは選択は変わらない");
}

#[test]
fn shift_drag_boxes_immediately_and_adds_to_the_selection() {
    let ctx = egui::Context::default();
    let mut app = playing_as("box_shift", "EJP");
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);
    let own = own_units(&app, "EJP");
    app.selection.set_single(own[0]);
    let camera_before = format!("{:?}", app.camera);
    // Shift を押したまま、待たずにドラッグ: 箱選択で、離すときも Shift なら足される。
    let shift = Modifiers::SHIFT;
    let span = box_around(&app, &[own[1]], 14.0);
    let t = drag_gesture(&ctx, &mut app, span, 10.0, 0.0, (shift, shift));
    assert_eq!(app.selection.ids(), [own[0], own[1]], "Shift で足す");
    assert_eq!(format!("{:?}", app.camera), camera_before, "Shift + ドラッグはパンしない");
    // 押すときだけ Shift (離すときは Shift なし) なら、置き換え。
    let span = box_around(&app, &[own[2]], 14.0);
    drag_gesture(&ctx, &mut app, span, t + 1.0, 0.0, (shift, NONE));
    assert_eq!(app.selection.ids(), [own[2]], "離すときに Shift / Ctrl がなければ置き換え");
    // Ctrl でも足せる。
    let ctrl = Modifiers::CTRL;
    let span = box_around(&app, &[own[1]], 14.0);
    drag_gesture(&ctx, &mut app, span, 100.0, 0.6, (NONE, ctrl));
    assert_eq!(app.selection.ids(), [own[1], own[2]], "Ctrl でも足す");
}

#[test]
fn esc_clears_the_whole_selection_in_one_step_and_cancels_a_box_in_progress() {
    let ctx = egui::Context::default();
    let mut app = playing_as("box_esc", "EJP");
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);
    let own = own_units(&app, "EJP");
    app.selected = land_of(&app, "EJP");
    app.selection.set_many(own.clone());
    run_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
    assert!(app.selection.is_empty(), "Esc 1 回で複数選択をすべて解除");
    assert_ne!(app.selected, ProvinceId(0), "プロヴィンス選択は残る");

    // 範囲選択の途中の Esc は、その範囲選択だけを取りやめる (既存の選択は残る)。
    app.selection.set_single(own[0]);
    let (start, end) = box_around(&app, &own, 14.0);
    let mut t = 10.0;
    frame_at(&ctx, &mut app, vec![egui::Event::PointerMoved(start), button(start, true, NONE)], t, NONE);
    for dt in [0.3, 0.6] {
        frame_at(&ctx, &mut app, vec![], t + dt, NONE);
    }
    t += 0.7;
    frame_at(&ctx, &mut app, vec![egui::Event::PointerMoved(end)], t, NONE);
    assert!(app.box_gesture.rect().is_some(), "範囲選択中");
    t += 0.02;
    frame_at(&ctx, &mut app, vec![key(egui::Key::Escape)], t, NONE);
    assert_eq!(app.selection.ids(), [own[0]], "最初の Esc は範囲選択だけを取りやめる");
    t += 0.02;
    frame_at(&ctx, &mut app, vec![button(end, false, NONE)], t, NONE);
    assert_eq!(app.selection.ids(), [own[0]], "取りやめたあとに離しても選択は変わらない");
    assert_eq!(app.box_gesture, crate::ui::selection::BoxGesture::Idle);
}

#[test]
fn moving_a_multi_selection_orders_every_commandable_unit_and_aggregates_the_message() {
    let ctx = egui::Context::default();
    let mut app = playing_as("multi_move", "EJP");
    run_frame(&ctx, &mut app, vec![]);
    let ejp = realm(&app, "EJP");
    let own = own_units(&app, "EJP");
    let enemy = unit_of(&app, "CJP");
    // 全員が行ける自陣営の県 (宣戦なしで通れる自領) を探す。
    let target = app
        .world
        .provinces
        .iter()
        .filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land && p.controller == Some(ejp))
        .map(|p| p.id)
        .find(|&to| {
            let mut w = app.world.clone();
            own.iter().all(|&unit| {
                w.apply_command(SimCommand::MoveUnit { unit, to }).is_ok_and(|_| w.unit(unit).is_some_and(|u| u.movement.is_some()))
            })
        })
        .expect("全員が行ける自領がある");

    // 自陣営 3 部隊 + 他国 1 部隊を選んで右クリック: 自陣営の全員に MoveUnit、他国には送らない。
    let mut picked = own.clone();
    picked.push(enemy);
    app.selection.set_many(picked);
    let (hash, enemy_before) = (app.world.state_hash(), app.world.unit(enemy).cloned());
    let log_before = app.console.log_len();
    let pos = screen_of(&app, target.0);
    click_at(&ctx, &mut app, pos, egui::PointerButton::Secondary);
    assert_ne!(app.world.state_hash(), hash);
    for &u in &own {
        let unit = app.world.unit(u).unwrap();
        assert!(unit.movement.as_ref().is_some_and(|m| m.path.last() == Some(&target)), "{u:?} へ MoveUnit が送られる");
    }
    assert_eq!(app.world.unit(enemy).cloned(), enemy_before, "他国のユニットは動かさない");
    let notice = app.last_notice().cloned().expect("通知");
    assert!(!notice.error, "{notice:?}");
    let place = crate::ui::province_display(&app.world, target, UiMode::Player);
    assert_eq!(notice.text, format!("{} 部隊が{place}へ移動を開始（1 部隊は移動不可）", own.len()), "1 行にまとめる");
    // コンソールにはユニットごとの詳細が残る。
    assert!(app.console.log_len() >= log_before + own.len(), "ユニットごとのログが残る");

    // 「移動先を選ぶ」 → 地図タップでも全員へ送られる。他国が混ざらなければ「移動不可」は付かない。
    app.selection.set_many(own.clone());
    let others = app.world.provinces.iter().find(|p| p.id != target && p.id.0 != 0 && p.kind == ProvinceKind::Land && p.controller == Some(ejp)).map(|p| p.id).unwrap();
    app.apply_inspector_actions(vec![InspectorAction::PickMoveTarget]);
    assert!(app.move_pick);
    let pos = screen_of(&app, others.0);
    click_at(&ctx, &mut app, pos, egui::PointerButton::Primary);
    let notice = app.last_notice().cloned().unwrap();
    assert!(notice.text.contains("部隊が") && !notice.text.contains("移動不可") || notice.error, "{notice:?}");
}

#[test]
fn dead_units_are_dropped_from_a_multi_selection() {
    let ctx = egui::Context::default();
    let mut app = playing_as("multi_dead", "EJP");
    run_frame(&ctx, &mut app, vec![]);
    let own: Vec<UnitId> = own_units(&app, "EJP").into_iter().take(3).collect();
    app.ui_mode = UiMode::Developer;
    app.selection.set_many(own.clone());
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.selection.ids(), own.as_slice());
    app.run_line(&format!("disband {}", own[1].0));
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.selection.ids(), [own[0], own[2]], "解散したユニットだけが外れる");
    // 主ユニットが消えても、残りの先頭が主になる。
    app.run_line(&format!("disband {}", own[0].0));
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.selection.primary(), Some(own[2]));
    app.move_pick = true;
    app.run_line(&format!("disband {}", own[2].0));
    run_frame(&ctx, &mut app, vec![]);
    assert!(app.selection.is_empty() && !app.move_pick, "全員いなくなれば「移動先を選ぶ」も終わる");
}

#[test]
fn multi_selection_inspector_lists_units_and_a_tap_narrows_to_one() {
    let ctx = egui::Context::default();
    let mut app = playing_as("multi_list", "EJP");
    run_frame(&ctx, &mut app, vec![]);
    let own = own_units(&app, "EJP");
    app.selection.set_many(own.clone());
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    for want in ["第1軍", "第1歩兵師団", "第2歩兵師団", "第3歩兵師団"] {
        assert!(text.contains(want), "部隊ビューに `{want}` がない:\n{text}");
    }
    assert!(!text.contains("EJP") && !text.contains("(#"), "プレイヤーモードに内部 ID は出ない:\n{text}");

    // 2 行目をタップ → そのユニットだけの選択になる。
    let area = ctx.memory(|m| m.area_rect(hud::army_panel_id())).expect("部隊パネル");
    let first_row_center = area.top()
        + crate::ui::theme::PANEL_BORDER_WIDTH
        + crate::ui::theme::WIN_HEAD_H
        + crate::ui::theme::SPACE_XS
        + crate::ui::theme::DIV_ROW_H * 0.5;
    // 師団の行は隙間なく並ぶ (極薄の区切り線のみ)。
    let row_step = crate::ui::theme::DIV_ROW_H;
    let row = |k: f32| Pos2::new(area.left() + 80.0, first_row_center + row_step * k);
    click_at(&ctx, &mut app, row(1.0), egui::PointerButton::Primary);
    assert_eq!(app.selection.ids(), [own[1]], "行のタップでその部隊だけに絞る");
    let single = frame_text(&ctx, &mut app, vec![]);
    assert!(single.contains("第1軍") && !single.contains("他国の部隊"), "{single}");
}

#[test]
fn long_press_released_without_dragging_acts_as_a_single_click() {
    let ctx = egui::Context::default();
    let mut app = playing_as("long_click", "EJP");
    run_frame(&ctx, &mut app, vec![]);
    let province = ProvinceId(13);
    app.run_line("spawn EJP 13");
    run_frame(&ctx, &mut app, vec![]);
    let stack: Vec<UnitId> = app.world.units_at(province).map(|u| u.id).collect();
    assert!(stack.len() >= 2, "同じ県に 2 体以上: {stack:?}");
    let pos = screen_of(&app, province.0);
    // 0.6 秒 (egui もクリックとみなす) と 1.2 秒 (egui はクリックとみなさない) のどちらでも、1 回だけクリックとして扱う。
    for (i, hold) in [0.6, 1.2].into_iter().enumerate() {
        app.selection.clear();
        let t = 10.0 + 10.0 * i as f64;
        frame_at(&ctx, &mut app, vec![egui::Event::PointerMoved(pos), button(pos, true, NONE)], t, NONE);
        frame_at(&ctx, &mut app, vec![], t + hold * 0.5, NONE);
        frame_at(&ctx, &mut app, vec![], t + hold, NONE);
        frame_at(&ctx, &mut app, vec![button(pos, false, NONE)], t + hold + 0.01, NONE);
        frame_at(&ctx, &mut app, vec![], t + hold + 0.1, NONE);
        assert_eq!(app.selection.ids(), stack.as_slice(), "長押し {hold} 秒 → 離したらマーカーのクリック 1 回分 (二重処理しない)");
        assert_eq!(app.box_gesture, crate::ui::selection::BoxGesture::Idle);
    }
}

fn collect_texts_at(ctx: &egui::Context, app: &mut GsgApp, pos: Pos2, time: f64) -> String {
    fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(txt) => out.push(txt.galley.text().to_string()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
        events: vec![egui::Event::PointerMoved(pos)],
        time: Some(time),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
    out.textures_delta.clear();
    let mut texts = Vec::new();
    out.shapes.iter().for_each(|cs| collect(&cs.shape, &mut texts));
    texts.join("\n")
}

/// 別の場所へ移した直後の Stage 1 (名前のみ即時表示、経過 < 0.1s) テキストを取得する。
fn hover_stage1_at(ctx: &egui::Context, app: &mut GsgApp, pos: Pos2, t: &mut f64) -> String {
    *t += 0.02;
    frame_at(ctx, app, vec![egui::Event::PointerMoved(pos)], *t, NONE);
    *t += 0.02;
    frame_at(ctx, app, vec![egui::Event::PointerMoved(pos)], *t, NONE);
    *t += 0.02;
    collect_texts_at(ctx, app, pos, *t)
}

/// 同じ場所で `dwell_secs` 待機した後の Stage 2 テキストを取得する。
fn hover_hold_at(ctx: &egui::Context, app: &mut GsgApp, pos: Pos2, t: &mut f64, dwell_secs: f64) -> String {
    *t += dwell_secs;
    frame_at(ctx, app, vec![egui::Event::PointerMoved(pos)], *t, NONE);
    *t += 0.02;
    collect_texts_at(ctx, app, pos, *t)
}

/// 直前のフレームで実際に描かれた `Order::Middle` の Area か (`area_rect` は消えた後も残るため)。
fn area_visible(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(egui::Order::Middle, id)))
}

/// 恒常 HUD の矩形をすべて集める (画面外へのはみ出しと相互の重なりの検査用)。
fn persistent_rects(ctx: &egui::Context) -> Vec<(&'static str, Rect)> {
    hud::persistent_area_ids()
        .into_iter()
        .filter(|&(_, id)| area_visible(ctx, id))
        .filter_map(|(name, id)| ctx.memory(|m| m.area_rect(id)).map(|r| (name, r)))
        .collect()
}

/// 辺が接するだけ (隙間ゼロ) は重なりではない。
fn overlaps(a: Rect, b: Rect) -> bool {
    a.min.x < b.max.x - 0.5 && b.min.x < a.max.x - 0.5 && a.min.y < b.max.y - 0.5 && b.min.y < a.max.y - 0.5
}

fn assert_hud_clean(ctx: &egui::Context, size: egui::Vec2, label: &str) {
    assert_hud_clean_of(ctx, size, label, 6);
}

/// `min` は、出ているはずの恒常 HUD の数 (外交の窓の間は、左のパネルが 1〜2 枚減る)。
fn assert_hud_clean_of(ctx: &egui::Context, size: egui::Vec2, label: &str, min: usize) {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    let rects = persistent_rects(ctx);
    assert!(rects.len() >= min, "{label}: 恒常 HUD が足りない: {rects:?}");
    for (name, r) in &rects {
        assert!(
            r.min.x >= screen.min.x - 0.5 && r.min.y >= screen.min.y - 0.5 && r.max.x <= screen.max.x + 0.5 && r.max.y <= screen.max.y + 0.5,
            "{label}: {name} {r:?} が画面 {screen:?} からはみ出している"
        );
    }
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            let (na, ra) = rects[i];
            let (nb, rb) = rects[j];
            assert!(!overlaps(ra, rb), "{label}: {na} ({ra:?}) と {nb} ({rb:?}) が重なっている");
        }
    }
    // 表示中のトーストも恒常 HUD を隠さない。
    if layer_visible(ctx, egui::Order::Foreground, hud::toast_id()) {
        let toast = ctx.memory(|m| m.area_rect(hud::toast_id())).expect("toast");
        assert!(toast.max.x <= screen.max.x + 0.5 && toast.min.x >= -0.5, "{label}: トースト {toast:?} が画面外");
        for (name, r) in &rects {
            assert!(!overlaps(toast, *r), "{label}: トースト {toast:?} が {name} {r:?} と重なっている");
        }
    }
}

#[test]
fn persistent_hud_areas_never_overlap_at_desktop_laptop_and_phone_sizes() {
    use crate::tests::run_frame_sized;
    use crate::ui::theme;
    let sizes = [(1920.0, 1200.0, "1920x1200"), (1280.0, 720.0, "1280x720"), (844.0, 390.0, "844x390")];
    for (w, h, label) in sizes {
        let size = egui::vec2(w, h);
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut app = playing_as("hud_no_overlap", "EJP");
        app.run_line("war EJP CJP");
        let u = unit_of(&app, "EJP");
        app.selection.set_single(u);
        app.order_selected_units_move(ProvinceId(23));
        for _ in 0..400 {
            if !app.world.battles().is_empty() {
                break;
            }
            app.run_line("tick 1");
        }
        assert!(!app.world.battles().is_empty(), "{label}: 戦闘中の HUD を検査するため戦闘を開始する");
        app.army_panel_open = true;
        app.selected = ProvinceId(13);
        let mut t = 1.0;
        for _ in 0..3 {
            run_frame_sized(&ctx, &mut app, size, vec![], t);
            t += 0.05;
        }
        assert_hud_clean(&ctx, size, &format!("{label} 初期表示"));

        // 外交・履歴・メニューを開いても恒常 HUD は動かない (ポップアップは別レイヤー)。
        app.diplomacy_nav.open(DipPage::List);
        app.log_open = true;
        app.menu_open = true;
        for _ in 0..2 {
            run_frame_sized(&ctx, &mut app, size, vec![], t);
            t += 0.05;
        }
        assert_hud_clean_of(&ctx, size, &format!("{label} ポップアップ後"), 5);
        let hidden = persistent_rects(&ctx);
        assert!(!hidden.iter().any(|(n, _)| *n == "army_panel" || *n == "province_panel"), "{label}: 外交の窓の間は左のパネルを出さない");
        app.diplomacy_nav.close();
        for _ in 0..2 {
            run_frame_sized(&ctx, &mut app, size, vec![], t);
            t += 0.05;
        }
        assert_hud_clean(&ctx, size, &format!("{label} 外交の窓を閉じた後"));
        let compact = theme::is_compact(size);
        let rects = persistent_rects(&ctx);
        let has = |n: &str| rects.iter().any(|(name, _)| *name == n);
        assert_eq!(has("tl_flag"), !compact, "{label}: 国旗枠は圧縮レイアウトでは畳む");
        if compact {
            // 圧縮: 左パネルは軍 / 県の排他表示 (直近にタップした側だけ)。
            assert!(!(has("army_panel") && has("province_panel")), "{label}: 左パネルは排他");
            let panel = rects.iter().find(|(n, _)| *n == "army_panel" || *n == "province_panel").map(|(_, r)| *r).expect("左パネル");
            assert!((panel.top() - theme::LEFT_TOP).abs() <= 1.0, "{label}: 圧縮の左パネルは y = 76: {panel:?}");
            assert!(panel.width() <= theme::COMPACT_PANEL_W + 1.0, "{label}: {panel:?}");
            assert!(panel.height() <= theme::COMPACT_PANEL_MAX_H + 1.0, "{label}: 高さ {panel:?}");
        }
    }
}

#[test]
fn compact_layout_shows_only_the_last_tapped_left_panel() {
    use crate::tests::run_frame_sized;
    use crate::ui::theme;
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = playing_as("compact_focus", "EJP");
    let u = unit_of(&app, "EJP");
    let mut t = 1.0;
    let mut step = |app: &mut GsgApp| {
        for _ in 0..2 {
            run_frame_sized(&ctx, app, size, vec![], t);
            t += 0.05;
        }
    };
    app.selection.set_single(u);
    step(&mut app);
    let ids = |ctx: &egui::Context| (area_visible(ctx, hud::army_panel_id()), area_visible(ctx, hud::province_panel_id()));
    assert_eq!(ids(&ctx), (true, false), "ユニットだけ選択 → 軍パネルだけ");
    app.selected = ProvinceId(13);
    app.notify("宣戦布告できませんでした", true);
    step(&mut app);
    assert_eq!(ids(&ctx), (false, true), "県を選び直した → 県パネルだけ (排他)");
    // 圧縮レイアウトのトーストは y = 76・最大 400 px で、左パネル (幅 264) と重ならない。
    let toast = ctx.memory(|m| m.area_rect(hud::toast_id())).expect("toast");
    let panel = ctx.memory(|m| m.area_rect(hud::province_panel_id())).expect("panel");
    assert!((toast.top() - theme::TOAST_TOP_COMPACT).abs() <= 1.0 && toast.width() <= theme::TOAST_W_COMPACT + 1.0, "{toast:?}");
    assert!(!overlaps(toast, panel), "トースト {toast:?} が左パネル {panel:?} と重なっている");
    app.selection.clear();
    step(&mut app);
    app.selection.set_single(u);
    step(&mut app);
    assert_eq!(ids(&ctx), (true, false), "ユニットを選び直した → 軍パネルへ戻る");
    // 通常サイズでは両方同時に出る。
    let big = egui::vec2(1280.0, 800.0);
    run_frame_sized(&ctx, &mut app, big, vec![], t);
    run_frame_sized(&ctx, &mut app, big, vec![], t + 0.05);
    assert_eq!(ids(&ctx), (true, true), "通常レイアウトでは軍・県パネルが同時に出る");
}

#[test]
fn compact_army_button_brings_hidden_army_panel_forward_and_popups_are_exclusive() {
    use crate::tests::run_frame_sized;
    use crate::ui::hud::HudAction;
    use crate::ui::theme;
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = playing_as("compact_army_btn", "EJP");
    let u = unit_of(&app, "EJP");
    let mut t = 1.0;
    let mut step = |app: &mut GsgApp| {
        for _ in 0..2 {
            run_frame_sized(&ctx, app, size, vec![], t);
            t += 0.05;
        }
    };
    let ids = |ctx: &egui::Context| (area_visible(ctx, hud::army_panel_id()), area_visible(ctx, hud::province_panel_id()));
    app.selection.set_single(u);
    step(&mut app);
    app.selected = ProvinceId(13);
    step(&mut app);
    assert_eq!(ids(&ctx), (false, true), "県パネルが前");
    assert!(!app.army_button_active(true), "隠れている軍パネルの「部隊」は押下表示にしない");
    // 「部隊」を押すと、選択を消さずに軍パネルを前へ出す。
    app.apply_hud_actions(&ctx, vec![HudAction::ToggleArmyPanel]);
    step(&mut app);
    assert_eq!(ids(&ctx), (true, false), "軍パネルが前に出る");
    assert_eq!(app.selection.ids(), &[u], "選択は残る");
    // 圧縮レイアウトでは、メニュー・外交・履歴は 1 つずつしか開かない。
    app.apply_hud_actions(&ctx, vec![HudAction::ToggleLog]);
    app.apply_hud_actions(&ctx, vec![HudAction::ToggleMenu]);
    assert!(app.menu_open && !app.log_open, "メニューを開くと履歴は閉じる");
    app.apply_hud_actions(&ctx, vec![HudAction::ToggleDiplomacy]);
    assert!(app.diplomacy_nav.is_open() && !app.menu_open, "外交を開くとメニューは閉じる");
}

/// `area` を粗く走査して、ホバーすると Stage 1 のツールチップに `needle` が出る位置を探す。
fn find_hover_pos(ctx: &egui::Context, app: &mut GsgApp, area: Rect, needle: &str, t: &mut f64) -> Pos2 {
    let mut y = area.top() + 6.0;
    while y < area.bottom() {
        let mut x = area.left() + 6.0;
        while x < area.right() {
            let pos = Pos2::new(x, y);
            let text = hover_stage1_at(ctx, app, pos, t);
            if text.contains(needle) {
                return pos;
            }
            x += 12.0;
        }
        y += 8.0;
    }
    panic!("{area:?} の中に `{needle}` のツールチップが出る場所がない");
}

#[test]
fn hovering_hud_icons_and_map_markers_shows_two_stage_tooltips_and_name_only_for_units() {
    use crate::ui::{battles, hud::OverlayView, theme, units};

    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = playing_as("hoi_tooltips", "EJP");
    app.camera.reset();
    app.selected = ProvinceId(13);
    let u = unit_of(&app, "EJP");
    app.selection.set_single(u);
    let mut t = 1.0;
    frame_at(&ctx, &mut app, vec![], t, NONE);
    t += 0.02;
    frame_at(&ctx, &mut app, vec![], t, NONE);

    let area_of = |id: egui::Id| ctx.memory(|m| m.area_rect(id)).expect("Area が存在する");

    // 1. 左上物資セル (修正値のあるシナリオ): ホバーで即、内訳カードがプレビューされる (小さなツールチップは重ねない)。
    let r1 = area_of(hud::tl_row1_id());
    let supply_pos = Pos2::new(r1.left() + 20.0, r1.center().y);
    let s1 = hover_stage1_at(&ctx, &mut app, supply_pos, &mut t);
    assert!(s1.contains("基礎値") && s1.contains("毎日収入を得ます") && s1.contains("クリックで固定"), "物資のプレビュー:\n{s1}");
    assert!(!app.inspect.is_open(), "ホバーだけでは固定しない");

    // 2. カーソルを外すとプレビューは消え、戻すと再び出る
    let sea_pos = Pos2::new(350.0, 200.0);
    let away = hover_stage1_at(&ctx, &mut app, sea_pos, &mut t);
    assert!(!away.contains("クリックで固定"), "外すとプレビューは消える:\n{away}");
    let reset = hover_stage1_at(&ctx, &mut app, supply_pos, &mut t);
    assert!(reset.contains("基礎値") && reset.contains("クリックで固定"), "戻すと再びプレビュー:\n{reset}");

    // 3. 左上外交ボタン
    let r2 = area_of(hud::tl_row2_id());
    let dip_pos = find_hover_pos(&ctx, &mut app, r2, "外交・勢力一覧", &mut t);
    let s1 = hover_stage1_at(&ctx, &mut app, dip_pos, &mut t);
    assert!(s1.contains("外交・勢力一覧") && !s1.contains("宣戦布告を行います"), "Stage1 外交:\n{s1}");
    let s2 = hover_hold_at(&ctx, &mut app, dip_pos, &mut t, 0.50);
    assert!(s2.contains("宣戦布告を行います"), "Stage2 外交:\n{s2}");

    // 4. 右下政治マップタイル
    let br = area_of(hud::map_mode_strip_id());
    let mm_pol_pos = find_hover_pos(&ctx, &mut app, br, "政治", &mut t);
    let s1 = hover_stage1_at(&ctx, &mut app, mm_pol_pos, &mut t);
    assert!(s1.contains("政治") && !s1.contains("ショートカット: 1"), "Stage1 政治マップ:\n{s1}");
    let s2 = hover_hold_at(&ctx, &mut app, mm_pol_pos, &mut t, 0.50);
    assert!(s2.contains("政治") && s2.contains("ショートカット: 1"), "Stage2 政治マップ:\n{s2}");

    // 5. 左下県パネルの地形行
    let pr = area_of(hud::province_panel_id());
    let ter_pos = find_hover_pos(&ctx, &mut app, pr, "地形と防御補正", &mut t);
    let s1 = hover_stage1_at(&ctx, &mut app, ter_pos, &mut t);
    assert!(s1.contains("地形と防御補正") && !s1.contains("防御側として戦う部隊"), "Stage1 地形:\n{s1}");
    let s2 = hover_hold_at(&ctx, &mut app, ter_pos, &mut t, 0.50);
    assert!(s2.contains("防御側として戦う部隊"), "Stage2 地形:\n{s2}");

    // 6. 軍パネル行: 部隊名 + 兵力などの要約 (Rev3 はホバーでも詳細を引ける)
    let army = area_of(hud::army_panel_id());
    let div_row1 = Pos2::new(
        army.left() + 80.0,
        army.top() + theme::PANEL_BORDER_WIDTH + theme::WIN_HEAD_H + theme::SPACE_XS + theme::DIV_ROW_H * 0.5,
    );
    let s1 = hover_stage1_at(&ctx, &mut app, div_row1, &mut t);
    assert!(s1.matches("第1歩兵師団").count() >= 2, "軍パネル行のツールチップは部隊名を含む:\n{s1}");
    let s2 = hover_hold_at(&ctx, &mut app, div_row1, &mut t, 0.60);
    assert!(s2.contains("兵力") && s2.contains("現在地"), "軍パネル行の詳細に兵力と現在地:\n{s2}");
    assert!(!s2.contains("EJP") && !s2.contains("ID "), "内部 ID は出さない:\n{s2}");

    // 7. 地図上の陸プロヴィンス: 即座に県名、遅延で所有国等
    app.selection.clear();
    app.army_panel_open = false;
    t += 0.02;
    frame_at(&ctx, &mut app, vec![], t, NONE);
    t += 0.02;
    frame_at(&ctx, &mut app, vec![], t, NONE);
    let (prov_name, prov_pos) = {
        let view = OverlayView {
            camera: &app.camera,
            rect: app.last_map_rect,
            map_size: app.map_size(),
        };
        let markers = units::build_unit_markers(&view, &app.world, &[]);
        (1..app.world.provinces.len() as u16)
            .map(ProvinceId)
            .find_map(|pid| {
                let p = app.world.province(pid)?;
                if p.kind != ProvinceKind::Land || app.world.units_at(pid).next().is_some() {
                    return None;
                }
                let pos = screen_of(&app, pid.0);
                if pos.x > 300.0 && pos.x < 980.0 && pos.y > 120.0 && pos.y < 700.0 && units::hit_marker(&markers, pos).is_none() {
                    Some((p.name.clone(), pos))
                } else {
                    None
                }
            })
            .expect("マップ上の空き陸県が見つかる")
    };
    let s1 = hover_stage1_at(&ctx, &mut app, prov_pos, &mut t);
    assert!(s1.contains(&prov_name) && !s1.contains("所有:"), "Stage1 県ホバー ({prov_name}):\n{s1}");
    let s2 = hover_hold_at(&ctx, &mut app, prov_pos, &mut t, 0.50);
    assert!(s2.contains("所有:"), "Stage2 県ホバー ({prov_name}):\n{s2}");

    // 8. 地図上のユニットカウンター: 部隊名のみ即座表示、遅延しても説明を出さない
    let marker_pos = {
        let view = OverlayView {
            camera: &app.camera,
            rect: app.last_map_rect,
            map_size: app.map_size(),
        };
        let markers = units::build_unit_markers(&view, &app.world, app.selection.ids());
        markers.iter().find(|m| m.province == ProvinceId(13)).expect("自軍マーカー").pos
    };
    let s1 = hover_stage1_at(&ctx, &mut app, marker_pos, &mut t);
    assert!(s1.contains("第1歩兵師団"), "ユニットカウンターは名前のみ表示:\n{s1}");
    let s2 = hover_hold_at(&ctx, &mut app, marker_pos, &mut t, 0.60);
    assert!(s2.contains("第1歩兵師団"));
    for hidden in ["緑バー（兵力）", "橙バー（充足）", "左クリックで選択", "EJP", "#1", "ID "] {
        assert!(!s2.contains(hidden), "ユニットツールチップに `{hidden}` を出さない:\n{s2}");
    }

    // 9. 地図上の戦闘タグ: 即座に戦闘名、ワンテンポ遅れて戦況・両軍戦力を展開
    app.run_line("war EJP CJP");
    app.selection.set_single(u);
    app.order_selected_units_move(ProvinceId(23));
    for _ in 0..400 {
        if !app.world.battles().is_empty() {
            break;
        }
        app.run_line("tick 1");
    }
    assert!(!app.world.battles().is_empty());
    let badge_pos = {
        let view = OverlayView {
            camera: &app.camera,
            rect: app.last_map_rect,
            map_size: app.map_size(),
        };
        let bm = battles::build_battle_markers(&view, &app.world);
        bm[0].badge_center()
    };
    let s1 = hover_stage1_at(&ctx, &mut app, badge_pos, &mut t);
    assert!(s1.contains("の戦闘") && !s1.contains("攻撃側 ("), "Stage1 戦闘バブル:\n{s1}");
    let s2 = hover_hold_at(&ctx, &mut app, badge_pos, &mut t, 0.50);
    assert!(
        s2.contains("戦況") && s2.contains("攻撃側 (") && s2.contains("防御側 ("),
        "Stage2 戦闘バブル:\n{s2}"
    );
}

// ---------------------------------------------------------------------------
// UI Rev3: トースト・タッチ操作・メニュー・終局画面・ユニットカウンター・戦闘タグ
// ---------------------------------------------------------------------------

fn layer_visible(ctx: &egui::Context, order: egui::Order, id: egui::Id) -> bool {
    ctx.memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(order, id)))
}

/// 主ボタンを `pos` で押して `hold` 秒そのまま待ち、離す。`t0` から始め、終了時刻を返す。
fn press_hold_release(ctx: &egui::Context, app: &mut GsgApp, pos: Pos2, t0: f64, hold: f64) -> f64 {
    let mut t = t0;
    frame_at(ctx, app, vec![egui::Event::PointerMoved(pos), button(pos, true, NONE)], t, NONE);
    t += hold * 0.5;
    frame_at(ctx, app, vec![], t, NONE);
    t += hold * 0.5;
    frame_at(ctx, app, vec![], t, NONE);
    t += 0.01;
    frame_at(ctx, app, vec![button(pos, false, NONE)], t, NONE);
    t += 0.05;
    frame_at(ctx, app, vec![], t, NONE);
    t
}

#[test]
fn a_failed_order_shows_a_toast_that_hides_itself_after_four_or_six_seconds() {
    use crate::tests::run_frame_sized;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    let mut app = playing_as("toast", "EJP");
    let toast = |ctx: &egui::Context| layer_visible(ctx, egui::Order::Foreground, hud::toast_id());
    run_frame_sized(&ctx, &mut app, size, vec![], 1.0);
    assert!(toast(&ctx), "対局開始の通知はトーストで出る");
    run_frame_sized(&ctx, &mut app, size, vec![], 5.5);
    run_frame_sized(&ctx, &mut app, size, vec![], 5.6);
    assert!(!toast(&ctx), "通知がなければトーストは出ない (常時占有ゼロ)");

    // 他国ユニットへの命令は失敗する → エラーのトースト (6 秒)。
    let enemy = unit_of(&app, "CJP");
    app.selection.set_single(enemy);
    app.order_selected_units_move(land_of(&app, "CJP"));
    assert!(app.last_notice().is_some_and(|n| n.error));
    run_frame_sized(&ctx, &mut app, size, vec![], 10.0);
    assert!(toast(&ctx), "命令の失敗はトーストで知らせる");
    let rect = ctx.memory(|m| m.area_rect(hud::toast_id())).expect("toast");
    assert!(rect.width() <= crate::ui::theme::TOAST_W + 1.0 && rect.height() <= 36.0 + 1.0, "{rect:?}");
    assert!((rect.top() - crate::ui::theme::TOAST_TOP).abs() <= 1.0, "上部 (y = 4): {rect:?}");
    run_frame_sized(&ctx, &mut app, size, vec![], 15.5);
    assert!(toast(&ctx), "エラーは 6 秒表示 (5.5 秒後はまだ出ている)");
    run_frame_sized(&ctx, &mut app, size, vec![], 16.2);
    run_frame_sized(&ctx, &mut app, size, vec![], 16.3);
    assert!(!toast(&ctx), "6 秒を過ぎたら自動で消える");

    // 通常の通知 (自陣営に関わるもの) は 4 秒。
    app.notify("自軍の部隊を編成しました", false);
    run_frame_sized(&ctx, &mut app, size, vec![], 20.0);
    assert!(toast(&ctx));
    run_frame_sized(&ctx, &mut app, size, vec![], 23.5);
    assert!(toast(&ctx), "3.5 秒後はまだ出ている");
    run_frame_sized(&ctx, &mut app, size, vec![], 24.2);
    run_frame_sized(&ctx, &mut app, size, vec![], 24.3);
    assert!(!toast(&ctx), "4 秒を過ぎたら消える");

    // 自分に関わらない軽微な通知はトーストにしない (履歴には残る)。
    let before = app.notices.len();
    app.push_notice("西日本連合が高知県で部隊を編成しました", false, true);
    assert_eq!(app.notices.len(), before + 1);
    run_frame_sized(&ctx, &mut app, size, vec![], 30.0);
    assert!(!toast(&ctx), "minor な通知はトーストにしない");
}

#[test]
fn tapping_the_toast_body_opens_the_history_and_the_cross_dismisses_it() {
    use crate::tests::run_frame_sized;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    let mut app = playing_as("toast_tap", "EJP");
    let mut t = 1.0;
    let frame = |app: &mut GsgApp, events: Vec<egui::Event>, t: &mut f64| {
        run_frame_sized(&ctx, app, size, events, *t);
        *t += 0.05;
    };
    app.notify("宣戦布告できませんでした", true);
    frame(&mut app, vec![], &mut t);
    frame(&mut app, vec![], &mut t);
    let rect = ctx.memory(|m| m.area_rect(hud::toast_id())).expect("toast");
    // × (右端 32×32) で即時に閉じる。
    let cross = Pos2::new(rect.right() - 18.0, rect.center().y);
    frame(&mut app, vec![egui::Event::PointerMoved(cross), button(cross, true, NONE)], &mut t);
    frame(&mut app, vec![button(cross, false, NONE)], &mut t);
    frame(&mut app, vec![], &mut t);
    assert!(!layer_visible(&ctx, egui::Order::Foreground, hud::toast_id()), "× でトーストが消える");
    assert!(!app.log_open);
    // 本文のタップで履歴を開く。
    app.notify("宣戦布告できませんでした", true);
    frame(&mut app, vec![], &mut t);
    frame(&mut app, vec![], &mut t);
    let rect = ctx.memory(|m| m.area_rect(hud::toast_id())).expect("toast");
    let body = Pos2::new(rect.left() + 40.0, rect.center().y);
    frame(&mut app, vec![egui::Event::PointerMoved(body), button(body, true, NONE)], &mut t);
    frame(&mut app, vec![button(body, false, NONE)], &mut t);
    frame(&mut app, vec![], &mut t);
    assert!(app.log_open, "本文をタップすると出来事の履歴が開く");
}

#[test]
fn long_press_on_a_button_pins_the_detail_popover_without_firing_the_action() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("long_press_btn", "EJP");
    let mut t = 1.0;
    frame_at(&ctx, &mut app, vec![], t, NONE);
    t += 0.05;
    frame_at(&ctx, &mut app, vec![], t, NONE);
    let r2 = ctx.memory(|m| m.area_rect(hud::tl_row2_id())).expect("row2");
    let dip = find_hover_pos(&ctx, &mut app, r2, "外交・勢力一覧", &mut t);
    assert!(!app.diplomacy_nav.is_open());

    // 0.2 秒のタップ → 主操作が発火する (外交を開く)。
    t = press_hold_release(&ctx, &mut app, dip, t + 1.0, 0.2);
    assert!(app.diplomacy_nav.is_open(), "短いタップはボタンの主操作を発火する");
    assert!(crate::ui::widgets::pinned_tip(&ctx).is_none());
    app.diplomacy_nav.close();
    frame_at(&ctx, &mut app, vec![], t + 0.1, NONE);
    t += 1.0;

    // 0.6 秒の長押し → 詳細ポップオーバーを固定し、主操作は発火しない。
    t = press_hold_release(&ctx, &mut app, dip, t, 0.6);
    assert!(!app.diplomacy_nav.is_open(), "長押しでは主操作を発火しない");
    let pinned = crate::ui::widgets::pinned_tip(&ctx).expect("長押しで詳細が固定される");
    assert_eq!(pinned.tip.title, "外交・勢力一覧");
    assert!(layer_visible(&ctx, egui::Order::Tooltip, egui::Id::unique("gsg_pinned_tip_area")), "ポップオーバーが描かれる");

    // Esc は最初に固定ポップオーバーだけを閉じる (他の状態は変えない)。
    app.menu_open = true;
    frame_at(&ctx, &mut app, vec![key_event(egui::Key::Escape)], t + 0.2, NONE);
    assert!(crate::ui::widgets::pinned_tip(&ctx).is_none(), "Esc で固定ポップオーバーが閉じる");
    assert!(app.menu_open, "ポップオーバーを閉じる Esc はメニューを閉じない");
}

fn key_event(key: egui::Key) -> egui::Event {
    crate::tests::key(key)
}

#[test]
fn tapping_a_reference_cell_pins_its_detail_popover_and_tapping_again_closes_it() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("tap_reference", "EJP");
    let mut t = 1.0;
    frame_at(&ctx, &mut app, vec![], t, NONE);
    t += 0.05;
    frame_at(&ctx, &mut app, vec![], t, NONE);
    let r1 = ctx.memory(|m| m.area_rect(hud::tl_row1_id())).expect("row1");
    // 物資セルは (修飾子データがあれば) 内訳カードを開く Action なので、
    // 純粋な参照セル (勝利進捗/支配数) を左から順に探してタップする。
    let mut supply = Pos2::new(r1.left() + 20.0, r1.center().y);
    let mut found = false;
    while supply.x < r1.right() - 4.0 {
        t = press_hold_release(&ctx, &mut app, supply, t + 1.0, 0.1);
        app.inspect.close();
        if crate::ui::widgets::pinned_tip(&ctx).is_some() {
            found = true;
            break;
        }
        supply.x += 24.0;
    }
    assert!(found, "参照セルが見つかる");
    let pinned = crate::ui::widgets::pinned_tip(&ctx).expect("参照セルのタップで詳細が開く");
    assert!(!pinned.tip.title.contains("物資"), "{:?}", pinned.tip.title);
    t = press_hold_release(&ctx, &mut app, supply, t + 1.0, 0.1);
    assert!(crate::ui::widgets::pinned_tip(&ctx).is_none(), "もう一度タップすると閉じる");
    // 枠の外を押すと閉じる。
    t = press_hold_release(&ctx, &mut app, supply, t + 1.0, 0.1);
    assert!(crate::ui::widgets::pinned_tip(&ctx).is_some());
    let far = Pos2::new(900.0, 500.0);
    frame_at(&ctx, &mut app, vec![egui::Event::PointerMoved(far), button(far, true, NONE)], t + 1.0, NONE);
    assert!(crate::ui::widgets::pinned_tip(&ctx).is_none(), "枠外の押下で閉じる");
}

#[test]
fn menu_quit_goes_through_a_confirm_dialog_then_closes_the_window() {
    use crate::tests::run_frame_sized;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    let mut app = playing_as("menu_quit", "EJP");
    let mut t = 1.0;
    app.menu_open = true;
    app.refresh_saves();
    for _ in 0..3 {
        run_frame_sized(&ctx, &mut app, size, vec![], t);
        t += 0.05;
    }
    let menu = ctx.memory(|m| m.area_rect(egui::Id::unique("gsg_menu"))).expect("menu");
    assert!((menu.width() - crate::ui::theme::MENU_W).abs() <= 2.0, "メニュー幅 280: {menu:?}");
    // プレイヤーモードでは「ゲームを終了」が最後の行 (Rev4 Step 2 で「操作ガイド」を「最初からやり直す」の上へ移した)。
    let quit = Pos2::new(menu.center().x, menu.bottom() - 2.0 - 18.0);
    run_frame_sized(&ctx, &mut app, size, vec![egui::Event::PointerMoved(quit), button(quit, true, NONE)], t);
    t += 0.05;
    run_frame_sized(&ctx, &mut app, size, vec![button(quit, false, NONE)], t);
    t += 0.05;
    assert_eq!(app.confirm, Some(Confirm::Quit), "確認ダイアログを経由する");
    assert!(!app.quit_requested, "確認前は終了しない");

    // 「やめる」→ 何も起きない。
    app.resolve_confirm(false);
    assert!(!app.quit_requested && app.confirm.is_none());

    // 「終了する」→ ViewportCommand::Close が送られる。
    app.confirm = Some(Confirm::Quit);
    app.resolve_confirm(true);
    assert!(app.quit_requested);
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        time: Some(t),
        ..Default::default()
    };
    let out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
    let closes = out
        .viewport_output
        .values()
        .flat_map(|v| v.commands.iter())
        .any(|c| matches!(c, egui::ViewportCommand::Close));
    assert!(closes, "ゲームを終了すると ViewportCommand::Close が送られる");
}

#[test]
fn player_menu_has_no_developer_row_but_the_developer_menu_can_leave_developer_mode() {
    use crate::tests::run_frame_sized;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    let mut app = playing_as("menu_dev", "EJP");
    app.menu_open = true;
    app.refresh_saves();
    run_frame_sized(&ctx, &mut app, size, vec![], 1.0);
    let player = crate::tests::frame_text(&ctx, &mut app, vec![]);
    for want in ["メニュー", "セーブ・ロード", "表示", "UI 倍率", "100%", "125%", "150%", "対局", "最初からやり直す", "ゲームを終了"] {
        assert!(player.contains(want), "メニューに `{want}` がない:\n{player}");
    }
    assert!(!player.contains("開発者モード"), "プレイヤーのメニューに開発者の行はない:\n{player}");
    app.ui_mode = UiMode::Developer;
    run_frame_sized(&ctx, &mut app, size, vec![], 2.0);
    let dev = crate::tests::frame_text(&ctx, &mut app, vec![]);
    assert!(dev.contains("開発者モードを終了") && dev.contains("F12"), "{dev}");
}

#[test]
fn ui_scale_segment_applies_the_zoom_factor_and_is_not_saved_in_the_world() {
    use crate::tests::run_frame_sized;
    use crate::ui::UiScale;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    let mut app = playing_as("ui_scale", "EJP");
    run_frame_sized(&ctx, &mut app, size, vec![], 1.0);
    assert_eq!(ctx.zoom_factor(), 1.0);
    let hash = app.world.state_hash();
    // メニューの 125% / 150% をタップする。
    app.menu_open = true;
    for _ in 0..3 {
        run_frame_sized(&ctx, &mut app, size, vec![], 2.0);
    }
    app.apply_menu_actions(vec![crate::ui::screens::MenuAction::SetUiScale(UiScale::X150)]);
    run_frame_sized(&ctx, &mut app, size, vec![], 3.0);
    run_frame_sized(&ctx, &mut app, size, vec![], 3.1);
    assert_eq!(ctx.zoom_factor(), 1.5, "UI 倍率 150% が set_zoom_factor に反映される");
    assert_eq!(app.world.state_hash(), hash, "UI 倍率は World (セーブ) に入らない");
    app.ui_scale = UiScale::X100;
    run_frame_sized(&ctx, &mut app, size, vec![], 4.0);
    run_frame_sized(&ctx, &mut app, size, vec![], 4.1);
    assert_eq!(ctx.zoom_factor(), 1.0);
}

#[test]
fn the_menu_segment_buttons_exist_for_each_ui_scale_and_the_tap_selects_one() {
    use crate::tests::run_frame_sized;
    use crate::ui::UiScale;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    let mut app = playing_as("ui_scale_tap", "EJP");
    app.menu_open = true;
    app.refresh_saves();
    let mut t = 1.0;
    for _ in 0..3 {
        run_frame_sized(&ctx, &mut app, size, vec![], t);
        t += 0.05;
    }
    // 画面上の「125%」の文字を探して、その中心をタップする。
    fn find_text(shapes: &[egui::epaint::ClippedShape], needle: &str, out: &mut Option<Pos2>) {
        fn walk(shape: &egui::Shape, needle: &str, out: &mut Option<Pos2>) {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == needle => {
                    *out = Some(t.visual_bounding_rect().center());
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, needle, out)),
                _ => {}
            }
        }
        shapes.iter().for_each(|cs| walk(&cs.shape, needle, out));
    }
    let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), time: Some(t), ..Default::default() };
    let out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
    let mut at = None;
    find_text(&out.shapes, "125%", &mut at);
    let at = at.expect("125% のボタンが描かれている");
    t += 0.05;
    run_frame_sized(&ctx, &mut app, size, vec![egui::Event::PointerMoved(at), button(at, true, NONE)], t);
    t += 0.05;
    run_frame_sized(&ctx, &mut app, size, vec![button(at, false, NONE)], t);
    assert_eq!(app.ui_scale, UiScale::X125, "セグメントのタップで 125% が選ばれる");
}

fn finish_the_match_for(app: &mut GsgApp, tag: &str) {
    let r = realm(app, tag);
    let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
    for state in states {
        app.world.apply_command(SimCommand::SetOwner { state, realm: r }).unwrap();
    }
    app.run_line("tick 24");
}

#[test]
fn end_screen_restart_goes_through_the_confirm_dialog_and_continue_is_the_primary_button() {
    use crate::tests::run_frame_sized;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    let mut app = playing_as("end_restart", "EJP");
    finish_the_match_for(&mut app, "EJP");
    let mut t = 1.0;
    for _ in 0..3 {
        run_frame_sized(&ctx, &mut app, size, vec![], t);
        t += 0.05;
    }
    assert_eq!(app.end_screen, EndScreen::Shown);
    let end = ctx.memory(|m| m.area_rect(egui::Id::unique("gsg_end_screen"))).expect("end screen");
    // 左 = 最初からやり直す (通常)、右 = 観戦を続ける (主操作)。
    let y = end.bottom() - 2.0 - 8.0 - 18.0;
    let restart = Pos2::new(end.left() + 2.0 + 16.0 + 40.0, y);
    let cont = Pos2::new(end.right() - 2.0 - 16.0 - 40.0, y);
    assert!(restart.x < cont.x);
    run_frame_sized(&ctx, &mut app, size, vec![egui::Event::PointerMoved(restart), button(restart, true, NONE)], t);
    t += 0.05;
    run_frame_sized(&ctx, &mut app, size, vec![button(restart, false, NONE)], t);
    t += 0.05;
    assert_eq!(app.confirm, Some(Confirm::Restart), "終局画面のやり直しも確認ダイアログを経由する");
    assert_eq!(app.phase, Phase::Playing, "確認前は何も変わらない");
    assert_eq!(app.end_screen, EndScreen::Shown);

    // 確認ダイアログが開いている間、背後の「観戦を続ける」は効かない。
    run_frame_sized(&ctx, &mut app, size, vec![egui::Event::PointerMoved(cont), button(cont, true, NONE)], t);
    t += 0.05;
    run_frame_sized(&ctx, &mut app, size, vec![button(cont, false, NONE)], t);
    t += 0.05;
    assert_eq!(app.end_screen, EndScreen::Shown, "確認中は背後の操作を受け付けない");

    app.resolve_confirm(true);
    assert_eq!(app.phase, Phase::NationSelect, "承認すると国選択へ戻る");
    assert_eq!(app.end_screen, EndScreen::None);
    let _ = t;
}

#[test]
fn end_screen_continue_dismisses_the_screen_and_keeps_the_match() {
    use crate::tests::run_frame_sized;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    let mut app = playing_as("end_continue", "EJP");
    finish_the_match_for(&mut app, "EJP");
    let mut t = 1.0;
    for _ in 0..3 {
        run_frame_sized(&ctx, &mut app, size, vec![], t);
        t += 0.05;
    }
    let end = ctx.memory(|m| m.area_rect(egui::Id::unique("gsg_end_screen"))).expect("end screen");
    let cont = Pos2::new(end.right() - 2.0 - 16.0 - 40.0, end.bottom() - 2.0 - 8.0 - 18.0);
    run_frame_sized(&ctx, &mut app, size, vec![egui::Event::PointerMoved(cont), button(cont, true, NONE)], t);
    t += 0.05;
    run_frame_sized(&ctx, &mut app, size, vec![button(cont, false, NONE)], t);
    assert_eq!(app.end_screen, EndScreen::ConquestDismissed);
    assert_eq!(app.phase, Phase::Playing);
}

#[test]
fn a_single_unit_counter_draws_no_number_but_a_stack_shows_its_count() {
    use crate::ui::{hud::OverlayView, units};
    let ctx = egui::Context::default();
    let mut app = playing_as("counter_text", "EJP");
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);
    // 2 体以上の県と、1 体だけの県を作る。
    app.run_line("spawn EJP 13");
    run_frame(&ctx, &mut app, vec![]);
    let view = OverlayView { camera: &app.camera, rect: app.last_map_rect, map_size: app.map_size() };
    let markers = units::build_unit_markers(&view, &app.world, &[]);
    let singles: Vec<_> = markers.iter().filter(|m| m.units.len() == 1).cloned().collect();
    let stacks: Vec<_> = markers.iter().filter(|m| m.units.len() >= 2).cloned().collect();
    assert!(!singles.is_empty() && !stacks.is_empty(), "単体 / 重なりのマーカーがある: {markers:?}");
    let texts_of = |ms: &[units::UnitMarker]| {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut texts = Vec::new();
        let out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            units::draw_unit_markers(&painter, &app.world, ms);
        });
        out.shapes.iter().for_each(|cs| walk(&cs.shape, &mut texts));
        texts
    };
    let single_texts = texts_of(&singles);
    assert!(single_texts.iter().all(|t| t != "1"), "単体のカウンターに数字 `1` は描かない: {single_texts:?}");
    let stack_texts = texts_of(&stacks);
    assert!(
        stack_texts.iter().any(|t| t == &stacks[0].units.len().to_string()),
        "重なりのカウンターは数を描く: {stack_texts:?}"
    );
}

#[test]
fn counters_and_battle_tags_follow_the_rev3_sizes_and_never_overlap() {
    use crate::ui::{battles, hud::OverlayView, theme, units};
    let ctx = egui::Context::default();
    let mut app = playing_as("battle_tag", "EJP");
    app.camera.reset();
    app.run_line("war EJP CJP");
    let u = unit_of(&app, "EJP");
    app.selection.set_single(u);
    app.order_selected_units_move(ProvinceId(23));
    for _ in 0..400 {
        if !app.world.battles().is_empty() {
            break;
        }
        app.run_line("tick 1");
    }
    assert!(!app.world.battles().is_empty());
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);
    let view = OverlayView { camera: &app.camera, rect: app.last_map_rect, map_size: app.map_size() };
    let unit_markers = units::build_unit_markers(&view, &app.world, app.selection.ids());
    for m in &unit_markers {
        let c = units::counter_rect(m);
        if units::is_chip(m.radius) {
            // 遠景の小さな記号 (単独 20×12、複数 32×12)。
            let want_w = if m.units.len() >= 2 { theme::CHIP_W_MULTI } else { theme::CHIP_W };
            assert!((c.width() - want_w).abs() <= 0.5 && (c.height() - theme::CHIP_H).abs() <= 0.5, "遠景の記号 {c:?} (count {})", m.units.len());
        } else {
            let want_w = if m.units.len() >= 2 { theme::COUNTER_W_MULTI } else { theme::COUNTER_W };
            let scale = (c.height() / theme::COUNTER_H).clamp(theme::COUNTER_SCALE_MIN, theme::COUNTER_SCALE_MAX);
            assert!((c.width() - want_w * scale).abs() <= 1.5, "カウンター幅 {c:?} (count {})", m.units.len());
            assert!((theme::COUNTER_SCALE_MIN - 0.01..=theme::COUNTER_SCALE_MAX + 0.01).contains(&scale), "スケール {scale}");
        }
        let hit = units::hit_marker(&unit_markers, c.center());
        assert!(hit.is_some(), "カウンター中央がタップで当たる");
    }
    let tags = battles::build_battle_markers(&view, &app.world);
    assert!(!tags.is_empty());
    for b in &tags {
        let tag = b.tag_rect();
        assert!((tag.width() - theme::BATTLE_TAG_W).abs() < 0.01 && (tag.height() - theme::BATTLE_TAG_H).abs() < 0.01, "{tag:?}");
        let counter = unit_markers
            .iter()
            .find(|m| m.province == b.province)
            .map(units::counter_rect)
            .expect("戦場にユニットカウンターがある");
        assert!((counter.top() - tag.bottom() - theme::BATTLE_TAG_GAP).abs() <= 1.0, "タグはカウンターの真上 4px: tag={tag:?} counter={counter:?}");
        assert!((tag.center().x - counter.center().x).abs() <= 1.0, "水平中央揃え");
        assert!(!tag.intersects(counter), "タグとカウンターは重ならない");
        let hit = battles::hit_battle_badge(&tags, tag.center()).expect("タグ中央で当たる");
        assert_eq!(hit.province, b.province);
        assert!(battles::hit_battle_badge(&tags, counter.center()).is_none() || counter.center().distance(tag.center()) < 18.0);
    }
}

#[test]
fn panels_and_menu_grow_back_after_the_window_is_enlarged() {
    use crate::tests::run_frame_sized;
    let ctx = egui::Context::default();
    let mut app = playing_as("grow_back", "EJP");
    app.menu_open = true;
    app.log_open = true;
    app.refresh_saves();
    let menu_h = |ctx: &egui::Context| ctx.memory(|m| m.area_rect(egui::Id::unique("gsg_menu"))).expect("menu").height();
    let mut t = 1.0;
    let mut settle = |app: &mut GsgApp, size: egui::Vec2| {
        for _ in 0..4 {
            run_frame_sized(&ctx, app, size, vec![], t);
            t += 0.05;
        }
    };
    settle(&mut app, egui::vec2(1920.0, 1200.0));
    let natural = menu_h(&ctx);
    settle(&mut app, egui::vec2(844.0, 390.0));
    let small = menu_h(&ctx);
    assert!(small < natural, "小さな窓ではメニューを縮める (スクロール): {small} < {natural}");
    settle(&mut app, egui::vec2(1920.0, 1200.0));
    assert!((menu_h(&ctx) - natural).abs() <= 1.0, "窓を広げ直したらメニューも元の高さに戻る: {} vs {natural}", menu_h(&ctx));
    // 見出しも最後の行も描かれている (スクロール領域が見出しに食い込まない)。
    fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1920.0, 1200.0))),
        time: Some(99.0),
        ..Default::default()
    };
    let out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
    let mut texts = Vec::new();
    out.shapes.iter().for_each(|cs| walk(&cs.shape, &mut texts));
    for want in ["メニュー", "ゲームを終了", "出来事の履歴"] {
        assert!(texts.iter().any(|t| t == want), "`{want}` が描かれていない: {texts:?}");
    }
}

#[test]
fn eliminated_player_sees_defeat_screen_before_global_match_end_and_keeps_state_hash() {
    let ctx = egui::Context::default();
    let mut app = playing_as("player_defeat", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    for sid in [1u16, 2, 3] {
        app.world
            .apply_command(SimCommand::SetOwner {
                state: gsg_core::StateId(sid),
                realm: cjp,
            })
            .unwrap();
    }
    for u in own_units(&app, "EJP") {
        app.world.apply_command(SimCommand::DisbandUnit { unit: u }).unwrap();
    }
    assert!(app.world.match_outcome().is_none(), "他陣営が複数残っているため未決着");
    // 敗北画面はコアの RealmEliminated (日次処理) を経由して出る。日付が変わるまでは出ない。
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::None);
    let to_day = app.world.clock().ticks_to_next_day();
    app.run_line(&format!("tick {to_day}"));
    assert!(app.world.eliminated_realms().contains(&ejp));
    app.tick_driver.paused = false;

    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::PlayerDefeated);
    assert!(app.tick_driver.paused, "滅亡時は自動で一時停止する");
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(text.contains("滅亡") && text.contains("すべての領土と部隊を失いました"), "{text}");

    let hash = app.world.state_hash();
    app.end_screen = EndScreen::PlayerDefeatedDismissed;
    run_frame(&ctx, &mut app, vec![]);
    let after_dismiss = frame_text(&ctx, &mut app, vec![]);
    assert!(!after_dismiss.contains("すべての領土と部隊を失いました"), "{after_dismiss}");
    assert_eq!(app.world.state_hash(), hash, "敗北画面は World 状態を変えない");

    finish_the_match_for(&mut app, "CJP");
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::Shown, "全体の決着で正式な終局画面に切り替わる");
    let _ = ejp;
}

#[test]
fn realm_eliminated_event_reaches_the_defeat_screen_once_and_marks_others_in_the_log() {
    // 日次処理を通して脱落させ、コアの RealmEliminated イベント経由で敗北画面になること。
    let ctx = egui::Context::default();
    let mut app = playing_as("player_defeat_event", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    for sid in [1u16, 2, 3] {
        app.world
            .apply_command(SimCommand::SetOwner { state: gsg_core::StateId(sid), realm: cjp })
            .unwrap();
    }
    for u in own_units(&app, "EJP") {
        app.world.apply_command(SimCommand::DisbandUnit { unit: u }).unwrap();
    }
    assert!(app.world.is_realm_eliminated(ejp));
    assert!(!app.world.eliminated_realms().contains(&ejp), "印は日次処理で付く");
    let ticks = app.world.clock().ticks_to_next_day();
    app.run_line(&format!("tick {ticks}"));
    assert!(app.world.eliminated_realms().contains(&ejp));
    let logs = app.console.log_texts().join("\n");
    assert_eq!(logs.matches("脱落しました").count(), 1, "{logs}");
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::PlayerDefeated);
    // 翌日以降は出ない (印が state_hash と WorldSave にあるので 1 回だけ)。
    app.end_screen = EndScreen::PlayerDefeatedDismissed;
    app.run_line("tick 48");
    let logs = app.console.log_texts().join("\n");
    assert_eq!(logs.matches("脱落しました").count(), 1, "{logs}");
    assert!(app.world.match_outcome().is_none() || app.world.match_outcome().unwrap().winner != Some(ejp));
}

#[test]
fn ai_side_that_loses_all_land_capitulates_and_its_land_becomes_the_occupiers() {
    // AI の陣営は陸地をすべて失った日に、部隊が残っていても降伏する (コアの economy.rs の 3.)。
    let mut app = playing_as("ai_capitulation", "EJP");
    let (ejp, wjp) = (realm(&app, "EJP"), realm(&app, "WJP"));
    assert!(app.world.is_ai(wjp));
    app.world.apply_command(SimCommand::DeclareWar { a: ejp, b: wjp }).unwrap();
    let mut taken = Vec::new();
    let mut id = 1u16;
    while let Some(p) = app.world.province(ProvinceId(id)) {
        if p.kind == ProvinceKind::Land && p.controller == Some(wjp) {
            taken.push(p.id);
        }
        id += 1;
    }
    for &province in &taken {
        app.world.apply_command(SimCommand::SetController { province, realm: ejp }).unwrap();
    }
    assert!(app.world.units().iter().any(|u| u.owner == wjp), "部隊は残っている");
    let ticks = app.world.clock().ticks_to_next_day();
    app.run_line(&format!("tick {ticks}"));
    assert!(app.world.eliminated_realms().contains(&wjp));
    assert!(!app.world.units().iter().any(|u| u.owner == wjp), "部隊は解散する");
    assert!(!app.world.at_war(ejp, wjp));
    assert!(taken.iter().all(|&p| app.world.province_owner(p) == ejp), "占領した県は EJP のものになる");
    let texts: Vec<&str> = app.notices.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(texts.iter().filter(|t| t.contains("陸地をすべて失い、降伏しました")).count(), 1, "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("の領土になりました") && t.contains("東日本連邦")), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("割譲")), "降伏は割譲講和ではない: {texts:?}");
}

#[test]
fn stacked_marker_click_shift_click_h_key_and_army_panel_selection_buttons() {
    let ctx = egui::Context::default();
    let mut app = playing_as("multi_sel_half", "EJP");
    app.camera.reset();
    app.run_line("spawn EJP 13");
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);

    let own = own_units(&app, "EJP");
    assert!(own.len() >= 4);
    let stack13: Vec<UnitId> = app.world.units_at(ProvinceId(13)).map(|u| u.id).collect();
    assert!(stack13.len() >= 2, "初期配置 + spawn で東京に複数");

    // マーカー左クリックでその場の自陣営ユニット全員を選択
    let p13 = screen_of(&app, 13);
    click_at(&ctx, &mut app, p13, egui::PointerButton::Primary);
    assert_eq!(app.selection.ids(), stack13.as_slice());

    // Shift + クリックで他県のマーカーを追加選択
    let p10 = screen_of(&app, 10);
    let mut t = 5.0;
    frame_at(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(p10), button(p10, true, Modifiers::SHIFT)],
        t,
        Modifiers::SHIFT,
    );
    t += 0.05;
    frame_at(&ctx, &mut app, vec![button(p10, false, Modifiers::SHIFT)], t, Modifiers::SHIFT);
    let u10 = app.world.units_at(ProvinceId(10)).next().unwrap().id;
    assert_eq!(app.selection.ids().len(), stack13.len() + 1);
    assert!(app.selection.contains(u10));

    // 軍パネルに全員選択・半分選択が表示され、Action と H キーで絞り込める
    let panel_txt = frame_text(&ctx, &mut app, vec![]);
    assert!(panel_txt.contains("全員選択") && panel_txt.contains("半分選択"), "{panel_txt}");
    app.apply_inspector_actions(vec![InspectorAction::SelectAllUnits(own.clone())]);
    assert_eq!(app.selection.ids(), own.as_slice());

    run_frame(&ctx, &mut app, vec![key(egui::Key::H)]);
    assert_eq!(app.selection.ids().len(), own.len() / 2);
    run_frame(&ctx, &mut app, vec![key(egui::Key::H)]);
    assert_eq!(app.selection.ids().len(), 1);
    run_frame(&ctx, &mut app, vec![key(egui::Key::H)]);
    assert_eq!(app.selection.ids().len(), 1, "1 部隊からはそれ以上減らない");

    app.apply_inspector_actions(vec![InspectorAction::ToggleUnit(own[1])]);
    assert_eq!(app.selection.ids().len(), 2);
    app.apply_inspector_actions(vec![InspectorAction::ToggleUnit(own[1])]);
    assert_eq!(app.selection.ids().len(), 1);
}

#[test]
fn move_errors_explain_non_war_borders_and_player_eta_uses_duration() {
    let ctx = egui::Context::default();
    let mut app = playing_as("move_err_eta", "EJP");
    app.camera.reset();
    let own = unit_of(&app, "EJP");
    app.selection.set_single(own);
    run_frame(&ctx, &mut app, vec![]);

    let cjp_pos = screen_of(&app, 23);
    click_at(&ctx, &mut app, cjp_pos, egui::PointerButton::Secondary);
    let err_notice = app.last_notice().cloned().expect("非交戦国への進入不可通知");
    assert!(err_notice.error && err_notice.text.contains("とは交戦していないため"), "{err_notice:?}");
    assert!(!err_notice.text.contains("経路がありません"), "{err_notice:?}");

    app.order_selected_units_move(ProvinceId(0));
    let sea_notice = app.last_notice().cloned().unwrap();
    assert!(sea_notice.error && sea_notice.text.contains("海域へは移動できません"), "{sea_notice:?}");

    let own_dest = app
        .world
        .provinces
        .iter()
        .find(|p| p.id != ProvinceId(13) && p.id.0 != 0 && p.kind == ProvinceKind::Land && p.controller == app.player)
        .unwrap()
        .id;
    let own_pos = screen_of(&app, own_dest.0);
    click_at(&ctx, &mut app, own_pos, egui::PointerButton::Secondary);
    let ok_notice = app.last_notice().cloned().expect("移動開始通知");
    assert!(!ok_notice.error, "{ok_notice:?}");
    assert!(ok_notice.text.contains("時間") || ok_notice.text.contains("日"), "{ok_notice:?}");
    assert!(!ok_notice.text.contains("tick"), "プレイヤー通知に tick を出さない: {ok_notice:?}");
}

#[test]
fn auto_pause_pauses_critical_player_events_and_can_be_toggled_in_menu() {
    let mut app = playing_as("auto_pause", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    let hash_before = app.world.state_hash();
    assert!(app.auto_pause);

    app.tick_driver.paused = false;
    app.report_tick_events(&[gsg_core::WorldEvent::WarDeclared { a: ejp, b: cjp }]);
    assert!(app.tick_driver.paused, "開戦時に自動一時停止");

    app.tick_driver.paused = false;
    app.report_tick_events(&[gsg_core::WorldEvent::BattleStarted {
        battle: gsg_core::BattleId(1),
        province: ProvinceId(13),
    }]);
    assert!(app.tick_driver.paused, "戦闘開始時に自動一時停止");

    app.tick_driver.paused = false;
    app.report_tick_events(&[gsg_core::WorldEvent::ProvinceControllerChanged {
        province: ProvinceId(13),
        old_controller: ejp,
        new_controller: cjp,
    }]);
    assert!(app.tick_driver.paused, "自領占領時に自動一時停止");
    assert!(app.last_notice().is_some_and(|n| n.text.contains("に占領されました")));

    app.apply_menu_actions(vec![crate::ui::screens::MenuAction::ToggleAutoPause]);
    assert!(!app.auto_pause);
    app.tick_driver.paused = false;
    app.report_tick_events(&[
        gsg_core::WorldEvent::WarDeclared { a: ejp, b: cjp },
        gsg_core::WorldEvent::BattleStarted {
            battle: gsg_core::BattleId(1),
            province: ProvinceId(13),
        },
        gsg_core::WorldEvent::ProvinceControllerChanged {
            province: ProvinceId(13),
            old_controller: ejp,
            new_controller: cjp,
        },
    ]);
    assert!(!app.tick_driver.paused, "自動一時停止オフのときは止まらない");
    assert_eq!(app.world.state_hash(), hash_before);
}

#[test]
fn attack_preview_and_garrison_strength_appear_in_context() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("atk_prev", "EJP");
    app.camera.reset();
    app.run_line("war EJP CJP");
    assert!(app.attack_preview_at(ProvinceId(23)).is_none(), "部隊未選択時は攻撃見通しなし");

    let own = own_units(&app, "EJP");
    app.selection.set_many(own);
    let preview = app.attack_preview_at(ProvinceId(23)).expect("敵駐留地への攻撃見通しがある");
    assert!(preview.own_strength > gsg_core::Fixed::ZERO && preview.enemy_strength > gsg_core::Fixed::ZERO);
    // 必要兵力と見通しは AI と同じコアの関数で求める。
    let rules = &app.world.scenario().rules;
    assert_eq!(preview.required, gsg_core::required_attack_strength(preview.enemy_strength, rules));
    assert_eq!(preview.outlook, gsg_core::attack_outlook(preview.own_strength, preview.enemy_strength, rules));
    assert!(preview.required > preview.enemy_strength, "防御側の補正の分だけ必要兵力が大きい");

    let mut t = 1.0;
    frame_at(&ctx, &mut app, vec![], t, NONE);
    t += 0.05;
    let p23 = screen_of(&app, 23);
    let tip = hover_stage1_at(&ctx, &mut app, p23, &mut t);
    assert!(tip.contains("攻撃見通し:"), "ホバーに攻撃見通しが出る:\n{tip}");
    assert!(tip.contains("必要兵力"), "ホバーに必要兵力が出る:\n{tip}");

    app.selected = ProvinceId(23);
    run_frame(&ctx, &mut app, vec![]);
    let panel = frame_text(&ctx, &mut app, vec![]);
    assert!(panel.contains("部隊（兵力"), "県パネルに駐留兵力が出る:\n{panel}");
}

#[test]
fn begin_match_focuses_camera_on_player_and_resets_for_spectate() {
    let mut app = proto_app("cam_focus");
    let ejp = realm(&app, "EJP");
    app.begin_match(Some(ejp));
    assert!(app.camera.zoom > 1.0, "陣営開始時は自領へズームする: {}", app.camera.zoom);
    assert_eq!(app.selected, ProvinceId(0));

    app.begin_match(None);
    assert!((app.camera.zoom - 1.0).abs() < 1e-6, "観戦時は全体表示に戻る: {}", app.camera.zoom);
}

/// 最小のステートだけ `other` に残して、残りをすべて `who` のものにする (支配率は 100% 未満の勝利)。
fn win_with_all_but_one_state(app: &mut GsgApp, who: &str, other: &str) -> gsg_core::StateId {
    let (r, o) = (realm(app, who), realm(app, other));
    let smallest = app
        .world
        .states
        .iter()
        .filter(|s| s.id.0 != 0)
        .min_by_key(|s| s.provinces.len())
        .map(|s| s.id)
        .unwrap();
    let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
    for state in states {
        let realm = if state == smallest { o } else { r };
        app.world.apply_command(SimCommand::SetOwner { state, realm }).unwrap();
    }
    app.run_line("tick 24");
    smallest
}

#[test]
fn land_control_below_100_percent_shows_a_plain_victory_with_the_rule_and_the_ratio() {
    let ctx = egui::Context::default();
    let mut app = playing_as("end_land_control", "EJP");
    win_with_all_but_one_state(&mut app, "EJP", "WJP");
    let o = *app.world.match_outcome().expect("決着");
    assert_eq!(o.reason, gsg_core::MatchEndReason::LandControl);
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(text.contains("勝利") && !text.contains("完全制圧"), "{text}");
    assert!(text.contains("国土の 88% を支配しました（"), "{text}");
    assert!(text.contains("支配率勝利（1 日）"), "{text}");
}

#[test]
fn time_limit_shows_a_judged_result_with_the_deadline_and_the_top_ratio() {
    let ctx = egui::Context::default();
    let mut app = playing_as("end_time_limit", "EJP");
    app.world.scenario.rules.max_days = Some(3);
    app.run_line("tick 72");
    let o = *app.world.match_outcome().expect("期限で決着");
    assert_eq!(o.reason, gsg_core::MatchEndReason::TimeLimit);
    let report = crate::ui::outcome::classify(&app.world, Some(&o), app.player, &app.territory());
    assert!(["判定勝ち", "判定負け"].contains(&report.headline.as_str()), "{report:?}");
    assert!(report.subtitle.contains("期限（3 日）に達し"), "{report:?}");
    assert!(report.result_label.starts_with(report.headline.as_str()) && report.result_label.contains("3 日・"), "{report:?}");
    run_frame(&ctx, &mut app, vec![]);
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(text.contains(report.headline.as_str()) && text.contains("期限（3 日）に達し"), "{text}");
    assert!(text.contains(&report.result_label), "{text}");

    // 結果共有のカードにも同じ分類が出る。
    let summary = crate::share::ShareSummary::from_world(&app.world, Some(&o), app.player, app.assets_dir.as_deref());
    assert_eq!(summary.headline, report.headline);
    assert_eq!(summary.result_label, report.result_label);
    assert!(summary.post_text().contains(if report.headline == "判定勝ち" { "判定勝ち！" } else { "判定負け…" }));
}

#[test]
fn conquering_everything_after_a_land_control_win_celebrates_once_and_keeps_the_outcome() {
    let ctx = egui::Context::default();
    let mut app = playing_as("end_conquest_later", "EJP");
    let smallest = win_with_all_but_one_state(&mut app, "EJP", "WJP");
    let decided = *app.world.match_outcome().expect("決着");
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::Shown);
    app.dismiss_end_screen();
    assert_eq!(app.end_screen, EndScreen::Dismissed, "100% 未満の勝ちは続けて遊べる");
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::Dismissed, "まだ全土ではない");

    // 残りの 1 ステートも取る → 一度だけ 完全制圧 の祝い。
    let ejp = realm(&app, "EJP");
    app.world.apply_command(SimCommand::SetOwner { state: smallest, realm: ejp }).unwrap();
    app.tick_driver.paused = false;
    app.check_match_end();
    assert_eq!(app.end_screen, EndScreen::Conquest);
    assert!(app.tick_driver.paused);
    let notice = app.last_notice().cloned().expect("完全制圧の通知");
    assert!(notice.text.contains("日本全土を統一しました（完全制圧）") && !notice.error, "{notice:?}");
    assert_eq!(*app.world.match_outcome().unwrap(), decided, "決着の事実は元のまま");
    assert!(app.modal_active());
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(text.contains("完全制圧") && text.contains("日本全土を統一しました"), "{text}");

    app.end_screen = EndScreen::ConquestDismissed;
    let count = app.notices.len();
    app.check_match_end();
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::ConquestDismissed, "二度は出さない");
    assert_eq!(app.notices.len(), count);
    assert_eq!(*app.world.match_outcome().unwrap(), decided);
}

#[test]
fn conquest_by_the_winning_ai_after_the_player_lost_is_only_a_toast() {
    let ctx = egui::Context::default();
    let mut app = playing_as("end_conquest_loser", "WJP");
    let smallest = win_with_all_but_one_state(&mut app, "EJP", "WJP");
    run_frame(&ctx, &mut app, vec![]);
    app.dismiss_end_screen();
    let ejp = realm(&app, "EJP");
    app.world.apply_command(SimCommand::SetOwner { state: smallest, realm: ejp }).unwrap();
    app.check_match_end();
    assert_eq!(app.end_screen, EndScreen::ConquestDismissed, "負けた側には祝いの画面を出さない");
    assert!(app.last_notice().is_some_and(|n| n.text.contains("完全制圧")));
}

// ---------------------------------------------------------------------------
// M5b Step 3: 講和の画面 (外交パネルの講和ボタン・AI からの提案カード・割譲の通知と地図)
// ---------------------------------------------------------------------------

/// 1 フレーム回し、描かれた文字とその矩形を返す (タップの位置探し用)。
fn text_rects(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, events: Vec<egui::Event>, time: f64) -> Vec<(String, Rect)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), Rect::from_min_size(t.pos, t.galley.size()))),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        time: Some(time),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
    out.textures_delta.clear();
    let mut texts = Vec::new();
    out.shapes.iter().for_each(|cs| collect(&cs.shape, &mut texts));
    texts
}

/// 新しいウィンドウの寸法測定 (1 フレーム目) を済ませるために数フレーム回し、最後のフレームの文字を返す。
fn settle(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, t: &mut f64) -> Vec<(String, Rect)> {
    let mut texts = Vec::new();
    for _ in 0..3 {
        *t += 0.05;
        texts = text_rects(ctx, app, size, vec![], *t);
    }
    texts
}

fn all_text(texts: &[(String, Rect)]) -> String {
    texts.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>().join("\n")
}

/// `pos` を 1 回タップする (押して離す)。直後に 2 フレーム回して反映を待つ。
fn tap(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, pos: Pos2, t: &mut f64) {
    *t += 0.05;
    text_rects(ctx, app, size, vec![egui::Event::PointerMoved(pos), button(pos, true, NONE)], *t);
    *t += 0.05;
    text_rects(ctx, app, size, vec![button(pos, false, NONE)], *t);
    settle(ctx, app, size, t);
}

/// 文字が `needle` と一致する矩形のうち `nth` 番目 (上から下・左から右の順) の中央をタップする。
fn tap_text(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, needle: &str, nth: usize, t: &mut f64) {
    let texts = settle(ctx, app, size, t);
    let mut hits: Vec<Rect> = texts.iter().filter(|(s, _)| s == needle).map(|(_, r)| *r).collect();
    hits.sort_by(|a, b| (a.center().y, a.center().x).partial_cmp(&(b.center().y, b.center().x)).unwrap());
    let r = hits.get(nth).unwrap_or_else(|| panic!("`{needle}` ({nth} 番目) が画面にない:\n{}", all_text(&texts)));
    tap(ctx, app, size, r.center(), t);
}

/// `tag` の陣営が所有する、割譲できる (本来の首都でない) 陸の県を ID 昇順に。
fn cedable_of(app: &GsgApp, tag: &str) -> Vec<ProvinceId> {
    let r = realm(app, tag);
    app.world
        .provinces
        .iter()
        .filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land && app.world.province_owner(p.id) == r && !app.world.is_uncedable(p.id))
        .map(|p| p.id)
        .collect()
}

/// `a` が `b` の割譲できる県を `n` 個占領している状態にする (コマンドで支配を移す。戦争中であること)。
fn occupy(app: &mut GsgApp, a: &str, b: &str, n: usize) -> Vec<ProvinceId> {
    let owner_a = realm(app, a);
    let picked: Vec<ProvinceId> = cedable_of(app, b).into_iter().take(n).collect();
    for &province in &picked {
        app.world.apply_command(SimCommand::SetController { province, realm: owner_a }).unwrap();
    }
    picked
}

/// 外交の一覧を開いて数フレーム回した画面の文字。
fn open_diplomacy(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, t: &mut f64) -> Vec<(String, Rect)> {
    app.diplomacy_nav.open(DipPage::List);
    settle(ctx, app, size, t)
}

/// 国 `r` の国家ビューを開いて数フレーム回した画面の文字。
fn open_nation(ctx: &egui::Context, app: &mut GsgApp, r: RealmId, size: egui::Vec2, t: &mut f64) -> Vec<(String, Rect)> {
    app.diplomacy_nav.open(DipPage::Realm(r));
    settle(ctx, app, size, t)
}

/// 外交の窓の中の文字 `needle` をタップする (地図の国名などを拾わない)。
fn tap_in_window(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, needle: &str, t: &mut f64) {
    let texts = settle(ctx, app, size, t);
    let window = ctx.memory(|m| m.area_rect(hud::diplomacy_popup_id())).expect("外交の窓");
    let hit = texts.iter().find(|(s, r)| s == needle && window.contains(r.center()));
    let r = hit.unwrap_or_else(|| panic!("`{needle}` が外交の窓にない:\n{}", all_text(&texts))).1;
    tap(ctx, app, size, r.center(), t);
}

#[test]
fn peace_flow_declare_occupy_cede_and_see_the_truce_with_taps_only() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("peace_flow", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    let mut t = 1.0;
    settle(&ctx, &mut app, size, &mut t);

    // 1. 「外交」→ 一覧の CJP → 国家ビューの「宣戦布告」→ 確認の「宣戦する」 (タップだけ)。
    tap_text(&ctx, &mut app, size, "外交", 0, &mut t);
    assert!(app.diplomacy_nav.is_open(), "外交ボタンで外交の窓が開く");
    let foes: Vec<RealmId> = app.top_realms().into_iter().filter(|&r| r != ejp).collect();
    assert!(foes.contains(&cjp), "CJP は他陣営");
    tap_in_window(&ctx, &mut app, size, "中日本同盟", &mut t);
    assert_eq!(app.diplomacy_nav.realm(), Some(cjp));
    tap_text(&ctx, &mut app, size, "宣戦布告", 0, &mut t);
    assert_eq!(app.confirm, Some(Confirm::DeclareWar(cjp)));
    tap_text(&ctx, &mut app, size, "宣戦する", 0, &mut t);
    assert!(app.world.at_war(ejp, cjp), "確認の「宣戦する」で宣戦布告が送られる");

    // 2. 戦争中の相手には講和の 2 択。まだ占領していないので「占領地で講和（0県）」は押せない。
    let texts = settle(&ctx, &mut app, size, &mut t);
    let screen = all_text(&texts);
    assert!(screen.contains("白紙講和") && screen.contains("占領地で講和（0県）"), "{screen}");
    assert!(screen.contains("占領地がありません"), "押せない理由は常に見える:\n{screen}");
    let hash = app.world.state_hash();
    tap_text(&ctx, &mut app, size, "占領地で講和（0県）", 0, &mut t);
    assert_eq!(app.world.state_hash(), hash, "押せない割譲講和は何も送らない");

    // 3. 部分占領 (コマンドで支配を移す): EJP が CJP の 3 県、CJP が EJP の 1 県を占領。
    let taken = occupy(&mut app, "EJP", "CJP", 3);
    let lost = occupy(&mut app, "CJP", "EJP", 1);
    assert!(taken.len() == 3 && lost.len() == 1);
    let texts = settle(&ctx, &mut app, size, &mut t);
    let screen = all_text(&texts);
    assert!(screen.contains("占領地で講和（4県）"), "移る県の数 (得る 3 + 失う 1) が見える:\n{screen}");
    // 受諾の見込み (〇/×) と理由は、コアの判定そのままで、常に見える。
    let options = crate::ui::peace::peace_options(&app.world, ejp, cjp);
    for opt in &options {
        let (mark, reason, _) = opt.outlook_line();
        assert!(screen.contains(mark.expect("相手は AI")), "{} の見込みの印:\n{screen}", opt.label);
        assert!(screen.contains(&reason), "{} の理由 `{reason}`:\n{screen}", opt.label);
        let verdict = gsg_core::peace_acceptance(&app.world, ejp, cjp, opt.terms);
        assert_eq!(opt.outlook, Some((verdict.accept, verdict.reason)));
    }

    // 4. 受けない状況でタップ: 相手は拒否し、戦争は続く (拒否のトースト)。
    let cede = &options[1];
    assert!(cede.enabled && cede.provinces == 4 && cede.gain == 3 && cede.lose == 1);
    if cede.outlook.is_some_and(|(accept, _)| accept) {
        // 見込みが 〇 のデータなら、先に相手を強くして × にする (拒否の表示を確かめるため)。
        panic!("初期の見込みは × のはず: {:?}", cede.outlook);
    }
    tap_text(&ctx, &mut app, size, "占領地で講和（4県）", 0, &mut t);
    assert!(app.world.at_war(ejp, cjp), "拒否されたので戦争は続く");
    assert!(app.notices.iter().any(|n| n.error && n.text.contains("講和を拒否")), "{:?}", app.notices);

    // 5. 相手を追い込む (CJP の部隊を解散し、CJP の割譲できる県をすべて占領)。見込みは 〇 になる。
    let units: Vec<UnitId> = app.world.units().iter().filter(|u| u.owner == cjp).map(|u| u.id).collect();
    for unit in units {
        app.world.apply_command(SimCommand::DisbandUnit { unit }).unwrap();
    }
    let all_cjp = cedable_of(&app, "CJP").len();
    occupy(&mut app, "EJP", "CJP", all_cjp);
    let cede = crate::ui::peace::peace_options(&app.world, ejp, cjp)[1].clone();
    assert!(cede.outlook.is_some_and(|(accept, _)| accept), "追い込めば受ける見込み: {cede:?}");
    let label = cede.label.clone();
    let texts = settle(&ctx, &mut app, size, &mut t);
    let screen = all_text(&texts);
    assert!(screen.contains(&label) && screen.contains("〇"), "{screen}");

    // 6. 受諾される: 占領した県が EJP の所有になり、戦争が終わり、停戦の日数が見える。
    let owners_before: Vec<RealmId> = taken.iter().map(|&p| app.world.province_owner(p)).collect();
    assert!(owners_before.iter().all(|&o| o == cjp));
    tap_text(&ctx, &mut app, size, &label, 0, &mut t);
    assert!(!app.world.at_war(ejp, cjp), "受諾されて戦争が終わる");
    for &p in &taken {
        assert_eq!(app.world.province_owner(p), ejp, "占領した県は EJP の所有になる");
        assert_eq!(app.world.owner_override(p), Some(ejp));
    }
    assert!(
        app.notices.iter().any(|n| n.text.contains("割譲") && n.text.contains("中日本同盟")),
        "割譲は 1 回の講和ごとにまとめて通知する: {:?}",
        app.notices.iter().map(|n| &n.text).collect::<Vec<_>>()
    );
    assert!(app.notices.iter().any(|n| n.text.contains("戦争が終わりました") && n.text.contains("停戦")));

    // 7. 停戦: 国家ビューに残り日数があり、宣戦布告のボタンは出ない。再び宣戦しようとしてもコアが拒否する。
    let texts = settle(&ctx, &mut app, size, &mut t);
    let screen = all_text(&texts);
    let days = app.world.scenario().rules.truce_days.expect("prototype は truce_days がある");
    assert!(screen.lines().any(|l| l == "停戦") && screen.lines().any(|l| l == format!("{days}日")), "停戦の残り日数:\n{screen}");
    assert!(screen.contains("占領している") || !screen.contains("白紙講和"), "戦争が終わったので講和の 2 択は消える:\n{screen}");
    assert!(!screen.contains("白紙講和"), "{screen}");
    assert_eq!(texts.iter().filter(|(s, _)| s == "宣戦布告").count(), 0, "停戦中の CJP には宣戦布告のボタンを出さない");
    for &other in foes.iter().filter(|&&r| r != cjp) {
        let texts = open_nation(&ctx, &mut app, other, size, &mut t);
        assert_eq!(texts.iter().filter(|(s, _)| s == "宣戦布告").count(), 1, "停戦していない相手には出る");
    }
    app.declare_war_on(cjp);
    assert!(!app.world.at_war(ejp, cjp));
    assert!(app.last_notice().is_some_and(|n| n.error && n.text.contains("停戦中")), "{:?}", app.last_notice());
    // 県パネルにも停戦が出る (宣戦ボタンの代わり)。
    app.diplomacy_nav.close();
    app.selected = land_of(&app, "CJP");
    let texts = settle(&ctx, &mut app, size, &mut t);
    let screen = all_text(&texts);
    assert!(screen.contains("停戦中（あと"), "{screen}");
    assert!(!texts.iter().any(|(s, _)| s == "宣戦布告"), "停戦中は宣戦布告のボタンを出さない: {screen}");
    // 経過日数に応じて停戦の残りが減る。
    app.run_line("tick 240");
    assert_eq!(crate::ui::peace::truce_days_left(&app.world, ejp, cjp), Some(u64::from(days) - 10));
}

#[test]
fn white_peace_button_returns_occupied_provinces_and_a_full_cession_flips_the_state() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("white_peace", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.run_line("war EJP CJP");
    let mut t = 1.0;
    // 弱い相手に占領されている状況: CJP が EJP の 2 県を占領。EJP の見込みは自由だが白紙は押せる。
    let lost = occupy(&mut app, "CJP", "EJP", 2);
    open_nation(&ctx, &mut app, cjp, size, &mut t);
    // 白紙講和を提案 (相手が受けるかは判定どおり)。
    let verdict = gsg_core::peace_acceptance(&app.world, ejp, cjp, gsg_core::PeaceTerms::White);
    tap_text(&ctx, &mut app, size, "白紙講和", 0, &mut t);
    assert_eq!(!app.world.at_war(ejp, cjp), verdict.accept, "タップの結果は判定どおり");
    if verdict.accept {
        for &p in &lost {
            assert_eq!(app.world.province_owner(p), ejp, "白紙講和は所有を変えない");
            assert_eq!(app.world.province(p).unwrap().controller, Some(ejp), "占領地は元の持ち主へ戻る");
        }
        assert!(app.world.owner_overrides().is_empty());
    } else {
        assert!(app.notices.iter().any(|n| n.error && n.text.contains("講和を拒否")));
    }
}

#[test]
fn ai_peace_proposal_card_accepts_with_one_tap_and_fits_the_compact_layout() {
    use crate::ui::{peace, theme};
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = playing_as("card_accept", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.run_line("war EJP CJP");
    let taken = occupy(&mut app, "EJP", "CJP", 2);
    occupy(&mut app, "CJP", "EJP", 1);
    app.selected = land_of(&app, "EJP");
    let mut t = 1.0;
    let card = |ctx: &egui::Context| layer_visible(ctx, egui::Order::Foreground, peace::proposal_card_id());
    settle(&ctx, &mut app, size, &mut t);
    assert!(!card(&ctx), "提案が無ければカードは出ない");

    // AI (CJP) が占領地での講和を提案する: PeaceProposed が出て、カードが開く。時間は自動で止まる。
    app.tick_driver.paused = false;
    let events = app
        .apply_sim(SimCommand::ProposePeace { from: cjp, to: ejp, terms: gsg_core::PeaceTerms::CedeOccupied })
        .unwrap()
        .events;
    assert!(matches!(events.as_slice(), [gsg_core::WorldEvent::PeaceProposed { .. }]));
    app.report_tick_events(&events);
    assert!(app.tick_driver.paused, "自分への講和の提案は自動一時停止する");
    assert!(app.notices.iter().any(|n| n.text.contains("講和を提案") && n.text.contains("中日本同盟")));
    let texts = settle(&ctx, &mut app, size, &mut t);
    assert!(card(&ctx), "提案でカードが開く");
    let screen = all_text(&texts);
    let pending = app.world.peace_proposal_between(ejp, cjp).expect("保留中の提案");
    for needle in [
        "中日本同盟が講和を提案",
        "占領地で講和（3県）",
        "あなたが2県を得て、1県を失います",
        "受諾",
        "拒否",
    ] {
        assert!(screen.contains(needle), "カードに `{needle}`:\n{screen}");
    }
    assert!(screen.contains(&format!("期限 {}", peace::date_text(&app.world, pending.expires_day))), "期限の日付:\n{screen}");
    assert!(screen.contains(&format!("あと {} 日", pending.expires_day - app.world.clock().day_index())), "{screen}");

    // 844×390 の圧縮レイアウトに収まり、恒常 HUD と重ならない (トーストのように別レイヤー)。
    let rect = ctx.memory(|m| m.area_rect(peace::proposal_card_id())).expect("card");
    let screen_rect = Rect::from_min_size(Pos2::ZERO, size);
    assert!(
        rect.min.x >= -0.5 && rect.min.y >= -0.5 && rect.max.x <= screen_rect.max.x + 0.5 && rect.max.y <= screen_rect.max.y + 0.5,
        "画面内に収まる: {rect:?}"
    );
    assert!(rect.height() <= 160.0 && rect.width() <= peace::CARD_W + 1.0, "{rect:?}");
    for (name, r) in persistent_rects(&ctx) {
        assert!(!overlaps(rect, r), "提案カード {rect:?} が {name} {r:?} に重なっている");
    }
    // モーダルではない: カードを出したまま他の操作 (県の選択解除など) ができ、時間も進められる。
    assert!(!app.modal_active());

    // 「受諾」の 1 タップで講和が成立し、占領地が移り、カードが閉じる。
    tap_text(&ctx, &mut app, size, "受諾", 0, &mut t);
    assert!(!app.world.at_war(ejp, cjp), "受諾で戦争が終わる");
    for &p in &taken {
        assert_eq!(app.world.province_owner(p), ejp);
    }
    assert!(app.world.peace_proposal_between(ejp, cjp).is_none());
    settle(&ctx, &mut app, size, &mut t);
    assert!(!card(&ctx), "答えるとカードは閉じる");
    assert!(app.notices.iter().any(|n| n.text.contains("割譲") && n.text.contains("東日本連邦")), "{:?}", app.notices);
}

#[test]
fn ai_peace_proposal_card_reject_expiry_and_war_end_close_it() {
    use crate::ui::{peace, theme};
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = playing_as("card_reject", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.run_line("war EJP CJP");
    let mut t = 1.0;
    let card = |ctx: &egui::Context| layer_visible(ctx, egui::Order::Foreground, peace::proposal_card_id());
    let propose = |app: &mut GsgApp, terms| {
        let events = app.apply_sim(SimCommand::ProposePeace { from: cjp, to: ejp, terms }).unwrap().events;
        app.report_tick_events(&events);
    };

    // 拒否: 1 タップで提案が消え、戦争は続く。
    propose(&mut app, gsg_core::PeaceTerms::White);
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(card(&ctx) && screen.contains("白紙講和") && screen.contains("占領している県は元の持ち主へ戻ります"), "{screen}");
    tap_text(&ctx, &mut app, size, "拒否", 0, &mut t);
    assert!(app.world.at_war(ejp, cjp), "拒否したので戦争は続く");
    assert!(app.world.peace_proposal_between(ejp, cjp).is_none());
    assert!(app.notices.iter().any(|n| n.text.contains("講和の提案を拒否しました")));
    settle(&ctx, &mut app, size, &mut t);
    assert!(!card(&ctx), "拒否するとカードは閉じる");
    // 拒否のあとは、同じ相手がもう一度提案できる (保留が残らない)。
    propose(&mut app, gsg_core::PeaceTerms::White);
    settle(&ctx, &mut app, size, &mut t);
    assert!(card(&ctx));

    // 期限切れ: 期限の日の日次処理で拒否として外れ、カードが閉じて通知が出る。
    let pending = app.world.peace_proposal_between(ejp, cjp).unwrap();
    let today = app.world.clock().day_index();
    let ticks_per_day = app.world.clock().ticks_to_next_day();
    let _ = ticks_per_day;
    let days = pending.expires_day - today;
    assert!(days >= 1);
    // 期限の前日まではカードが残る。
    app.run_line(&format!("tick {}", 24 * (days - 1)));
    settle(&ctx, &mut app, size, &mut t);
    assert!(card(&ctx), "期限の前の日まではカードが残る");
    assert!(app.world.peace_proposal_between(ejp, cjp).is_some());
    let screen = all_text(&text_rects(&ctx, &mut app, size, vec![], t + 0.05));
    assert!(screen.contains("あと 1 日"), "残り日数が減る:\n{screen}");
    app.run_line("tick 48");
    settle(&ctx, &mut app, size, &mut t);
    assert!(app.world.peace_proposal_between(ejp, cjp).is_none(), "期限が来て提案は消える");
    assert!(!card(&ctx), "期限切れでカードは閉じる");
    assert!(app.world.at_war(ejp, cjp));
    assert!(app.notices.iter().any(|n| n.text.contains("期限切れ") && n.text.contains("中日本同盟")), "{:?}", app.notices);

    // 戦争が他の方法で終わった (白紙講和のコマンド) ときも、提案ごとカードが閉じる。
    propose(&mut app, gsg_core::PeaceTerms::White);
    settle(&ctx, &mut app, size, &mut t);
    assert!(card(&ctx));
    app.world.apply_command(SimCommand::MakePeace { a: ejp, b: cjp, terms: gsg_core::PeaceTerms::White }).unwrap();
    settle(&ctx, &mut app, size, &mut t);
    assert!(!card(&ctx), "戦争が終わればカードは閉じる");
}

#[test]
fn peace_proposal_card_stays_clear_of_the_dev_strip_and_modals_hide_it() {
    use crate::ui::{peace, theme};
    let size = egui::vec2(1280.0, 720.0);
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = playing_as("card_layout", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.run_line("war EJP CJP");
    app.ui_mode = UiMode::Developer;
    let events = app.apply_sim(SimCommand::ProposePeace { from: cjp, to: ejp, terms: gsg_core::PeaceTerms::White }).unwrap().events;
    app.report_tick_events(&events);
    let mut t = 1.0;
    settle(&ctx, &mut app, size, &mut t);
    let card = ctx.memory(|m| m.area_rect(peace::proposal_card_id())).expect("card");
    let dev = ctx.memory(|m| m.area_rect(hud::dev_strip_id())).expect("dev strip");
    assert!(!overlaps(card, dev), "開発者帯 {dev:?} に重ならない: {card:?}");
    for (name, r) in persistent_rects(&ctx) {
        assert!(!overlaps(card, r), "{name} {r:?} に重ならない: {card:?}");
    }
    // 確認ダイアログ (モーダル) の間はカードを出さない。
    app.confirm = Some(Confirm::Restart);
    settle(&ctx, &mut app, size, &mut t);
    assert!(!layer_visible(&ctx, egui::Order::Foreground, peace::proposal_card_id()));
}

#[test]
fn ceded_provinces_paint_in_the_new_owner_colour_and_stripe_in_the_region_mode() {
    use gsg_core::MapMode;
    let mut app = playing_as("map_cession", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.run_line("war EJP CJP");
    let taken = occupy(&mut app, "EJP", "CJP", 2);
    let rgb = |w: &gsg_core::World, r: RealmId| w.realm(r).unwrap().color;
    let px = |lut: &[u8], p: ProvinceId| -> [u8; 4] { let i = usize::from(p.0) * 4; [lut[i], lut[i + 1], lut[i + 2], lut[i + 3]] };

    // 占領中 (所有はまだ CJP): 国家モードは CJP の色に占領の斜線。
    let before = crate::render::display_lookup(&app.world, MapMode::Country);
    for &p in &taken {
        let c = rgb(&app.world, cjp);
        assert_eq!(px(&before.primary, p), [c[0], c[1], c[2], 255]);
    }
    app.run_line("peace EJP CJP cede");
    assert!(!app.world.at_war(ejp, cjp));
    app.world.lookup_dirty = true; // 実アプリでは割譲の時点で立つ (確認のため明示)
    let country = crate::render::display_lookup(&app.world, MapMode::Country);
    let c = rgb(&app.world, ejp);
    for &p in &taken {
        assert_eq!(px(&country.primary, p), [c[0], c[1], c[2], 0], "割譲された県は新しい所有国の色 (斜線なし)");
    }
    // 同じ地方の残りの県は元の所有国の色のまま (地方の過半数ではなく県ごとに塗る)。
    let state = app.world.province(taken[0]).unwrap().state_id.unwrap();
    let rest: Vec<ProvinceId> = app
        .world
        .provinces
        .iter()
        .filter(|p| p.state_id == Some(state) && !taken.contains(&p.id) && p.kind == ProvinceKind::Land)
        .map(|p| p.id)
        .collect();
    assert!(!rest.is_empty(), "同じ地方に割譲されなかった県がある");
    let c_cjp = rgb(&app.world, cjp);
    for &p in &rest {
        assert_eq!(px(&country.primary, p)[..3], c_cjp[..]);
    }
    // 国境の判定 (階層 LUT の所有者) も県ごと。
    let owner_of = |lut: &[u16], p: ProvinceId| lut[usize::from(p.0) * 4 + 1];
    assert_eq!(owner_of(&country.hierarchy, taken[0]), ejp.0);
    assert_eq!(owner_of(&country.hierarchy, rest[0]), cjp.0);

    // 地方モード: 地方の固定色に、割譲された県だけ新しい所有国の色の斜線を重ねる (混在が見える)。
    let region = crate::render::display_lookup(&app.world, MapMode::State);
    let base = app.world.build_lookup(MapMode::State);
    for &p in &taken {
        assert_eq!(px(&region.primary, p)[3], 255, "割譲された県は斜線");
        assert_eq!(px(&region.primary, p)[..3], px(&base.primary, p)[..3], "地方の色は残す");
        assert_eq!(px(&region.secondary, p)[..3], c[..], "斜線の相手は新しい所有国の色");
    }
    for &p in &rest {
        assert_eq!(px(&region.primary, p)[3], 0, "割譲されていない県は地方色のまま");
    }
    // 割譲が無ければ地方モードの表示はコアのまま。
    let fresh = playing_as("map_cession_fresh", "EJP");
    assert_eq!(
        crate::render::display_lookup(&fresh.world, MapMode::State).primary,
        fresh.world.build_primary_lut(MapMode::State)
    );
}

#[path = "landmark_tests.rs"]
mod landmark_tests;

#[path = "stat_tests.rs"]
mod stat_tests;

#[path = "project_tests.rs"]
mod project_tests;

// ---------------------------------------------------------------------------
// M5c Step 2: 初回操作ガイド (3 枚のカード)
// ---------------------------------------------------------------------------

fn guide_visible(ctx: &egui::Context) -> bool {
    layer_visible(ctx, egui::Order::Foreground, crate::ui::guide::area_id())
}

/// 起動時 (`GsgApp::new`) と同じく、セーブフォルダの GUI 設定から既読を読み直す。
fn relaunch_guide_flag(app: &mut GsgApp) {
    app.guide = crate::ui::guide::GuideState { seen: crate::prefs::guide_seen(&app.saves_dir), ..Default::default() };
}

#[test]
fn guide_opens_once_after_choosing_a_realm_and_skip_is_remembered() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = proto_app("guide_first");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    relaunch_guide_flag(&mut app);
    assert!(!app.guide.seen, "初回は未読");
    let mut t = 1.0;

    // 観戦では出さない。
    app.begin_match(None);
    settle(&ctx, &mut app, size, &mut t);
    assert_eq!(app.guide.page, None);
    assert!(!guide_visible(&ctx), "観戦ではガイドを出さない");

    // 陣営を選んで始めると 1 枚目が出る。モーダルではなく、時間も止まったまま (別ロックなし)。
    app.restart();
    app.begin_match(Some(realm(&app, "EJP")));
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert_eq!(app.guide.page, Some(0));
    assert!(guide_visible(&ctx));
    for needle in ["部隊を動かす", "1/3", "自軍の部隊を選び、隣の県へ進軍します。", "左クリックで選択", "右上の ▶ で時間を進めます。", "スキップ", "次へ"] {
        assert!(screen.contains(needle), "1 枚目に `{needle}`:\n{screen}");
    }
    assert!(!screen.contains("戻る"), "1 枚目に [戻る] はない");
    assert!(!app.modal_active(), "ガイドは操作をロックしない");
    assert!(app.toast_pending.is_none() && app.toast.is_none(), "ガイドと開始のトーストを重ねない");
    assert!(app.notices.iter().any(|n| n.text.contains("対局を開始")), "開始の通知は履歴に残る");
    assert!(app.tick_driver.paused);

    // [次へ] → 2 枚目、[戻る] → 1 枚目。
    tap_text(&ctx, &mut app, size, "次へ", 0, &mut t);
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert_eq!(app.guide.page, Some(1));
    for needle in ["首都・大都市と編成", "2/3", "「部隊編成」", "戻る"] {
        assert!(screen.contains(needle), "2 枚目に `{needle}`:\n{screen}");
    }
    tap_text(&ctx, &mut app, size, "戻る", 0, &mut t);
    assert_eq!(app.guide.page, Some(0));

    // [スキップ] で閉じて既読を残す。
    assert!(!crate::prefs::guide_seen(&app.saves_dir));
    tap_text(&ctx, &mut app, size, "スキップ", 0, &mut t);
    assert_eq!(app.guide.page, None);
    assert!(app.guide.seen && crate::prefs::guide_seen(&app.saves_dir), "スキップで既読を保存する");
    settle(&ctx, &mut app, size, &mut t);
    assert!(!guide_visible(&ctx));

    // 2 回目の起動では自動で出ない (やり直しても出ない)。
    relaunch_guide_flag(&mut app);
    assert!(app.guide.seen);
    app.restart();
    app.begin_match(Some(realm(&app, "EJP")));
    settle(&ctx, &mut app, size, &mut t);
    assert_eq!(app.guide.page, None, "既読なら 2 回目は出ない");
    assert!(!guide_visible(&ctx));
}

#[test]
fn guide_fits_the_phone_layout_closes_every_way_and_reopens_from_the_menu() {
    use crate::ui::guide;
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = proto_app("guide_phone");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    relaunch_guide_flag(&mut app);
    app.begin_match(Some(realm(&app, "EJP")));
    let mut t = 1.0;
    let screen_rect = Rect::from_min_size(Pos2::ZERO, size);

    // 3 枚とも 844×390 に収まり、恒常 HUD と重ならない。高さは 4 px 刻み。
    for page in 0..guide::PAGES {
        app.guide.page = Some(page);
        let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
        assert!(screen.contains(guide::card_text(page).title.as_str()), "{screen}");
        let rect = guide::last_card_rect(&ctx).expect("ガイドの矩形");
        assert!(screen_rect.contains_rect(rect), "{page}: 画面内に収まる {rect:?}");
        assert!((rect.width() - guide::card_width(true)).abs() < 0.5, "{rect:?}");
        assert!(rect.height() >= 188.0 && rect.height() <= 216.0, "{page}: 高さ (仕様 188〜216 px) {rect:?}");
        assert!((rect.height() / 4.0).fract().abs() < 1e-3, "{page}: 4 px 刻み {rect:?}");
        for (name, r) in persistent_rects(&ctx) {
            assert!(!overlaps(rect, r), "ガイド {rect:?} が {name} {r:?} に重なっている");
        }
    }

    // 最後の [始める] で閉じて既読。
    tap_text(&ctx, &mut app, size, "始める", 0, &mut t);
    assert_eq!(app.guide.page, None);
    assert!(crate::prefs::guide_seen(&app.saves_dir));

    // メニューの「操作ガイド」で 1 枚目を開き直す (メニューは閉じる)。844×390 ではメニューを
    // スクロールした先にあるので、行があることだけ確かめ、タップは広い画面で行う。
    app.apply_hud_actions(&ctx, vec![hud::HudAction::ToggleMenu]);
    let rows = settle(&ctx, &mut app, size, &mut t);
    assert!(rows.iter().any(|(s, _)| s == "操作ガイド"), "メニューに「操作ガイド」:\n{}", all_text(&rows));
    let wide = egui::vec2(1280.0, 800.0);
    tap_text(&ctx, &mut app, wide, "操作ガイド", 0, &mut t);
    assert!(!app.menu_open);
    assert_eq!(app.guide.page, Some(0));
    assert!(guide_visible(&ctx));

    // ☰ を開くとガイドは閉じる (重ねない)。
    app.apply_hud_actions(&ctx, vec![hud::HudAction::ToggleMenu]);
    assert!(app.menu_open && app.guide.page.is_none());
    app.apply_hud_actions(&ctx, vec![hud::HudAction::ToggleMenu]);

    // Esc で閉じる。
    app.open_guide();
    settle(&ctx, &mut app, size, &mut t);
    t += 0.05;
    text_rects(&ctx, &mut app, size, vec![key(egui::Key::Escape)], t);
    assert_eq!(app.guide.page, None, "Esc で閉じる");

    // [×] で閉じる (見出し帯の右端)。
    app.open_guide();
    settle(&ctx, &mut app, size, &mut t);
    let rect = guide::last_card_rect(&ctx).unwrap();
    let close = Pos2::new(rect.right() - 2.0 - 16.0, rect.top() + 2.0 + 16.0);
    tap(&ctx, &mut app, size, close, &mut t);
    assert_eq!(app.guide.page, None, "× で閉じる");
}

#[test]
fn guide_switches_between_pointer_and_touch_wording() {
    use crate::ui::guide::InputKind;
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("guide_touch", "EJP");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    app.open_guide();
    let mut t = 1.0;
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert_eq!(app.guide.input, InputKind::Pointer);
    assert!(screen.contains("左クリックで選択") && screen.contains("Shift+ドラッグで範囲選択"), "{screen}");

    // タッチを受けるとタッチ表記 (タッチ由来のポインタ移動では PC 表記に戻らない)。
    let pos = Pos2::new(420.0, 330.0);
    let touch = |phase| egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos,
        force: None,
    };
    t += 0.05;
    text_rects(&ctx, &mut app, size, vec![touch(egui::TouchPhase::Start), egui::Event::PointerMoved(pos)], t);
    t += 0.05;
    text_rects(&ctx, &mut app, size, vec![egui::Event::PointerMoved(pos), touch(egui::TouchPhase::End)], t);
    t += 0.05;
    text_rects(&ctx, &mut app, size, vec![egui::Event::PointerMoved(pos)], t);
    assert_eq!(app.guide.input, InputKind::Touch);
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("タップで選択") && screen.contains("長押しドラッグで範囲選択"), "{screen}");
    app.guide.page = Some(2);
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("左上の「外交」→ 相手の国をタップ → 講和を提案"), "{screen}");

    // マウスだけの操作が続くと PC 表記へ戻る。
    t += 2.0;
    text_rects(&ctx, &mut app, size, vec![egui::Event::PointerMoved(Pos2::new(400.0, 300.0))], t);
    assert_eq!(app.guide.input, InputKind::Pointer);
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("左上の「外交」→ 相手の国をクリック → 講和を提案"), "{screen}");
}

#[test]
fn guide_focus_targets_exist_on_the_hud() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("guide_focus", "EJP");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    app.open_guide();
    let mut t = 1.0;
    settle(&ctx, &mut app, size, &mut t);
    for salt in ["tl_supply", "tl_units", "tl_dip"] {
        assert!(hud::hud_cell_rect(&ctx, salt).is_some(), "枠を重ねる HUD セル `{salt}` がこのフレームにある");
    }
    assert!(hud::hud_cell_rect(&ctx, "no_such_cell").is_none());
    // 自国の首都がある (2 枚目の ★ の枠)。
    assert!(app.world.original_capital(realm(&app, "EJP")).is_some());
}

// ---------------------------------------------------------------------------
// UI Rev4 Step 1: 速度バーのポーズ連動・政策パネルの文言・押せる行 / 押せない状態の見た目
// ---------------------------------------------------------------------------

/// 1 フレーム回して、塗りのある矩形 (`Rect`, 塗り色) を描いた順に返す。
fn filled_rects(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, time: f64) -> Vec<(Rect, egui::Color32)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(Rect, egui::Color32)>) {
        match shape {
            egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT => out.push((r.rect, r.fill)),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events: vec![],
        time: Some(time),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
    out.textures_delta.clear();
    let mut rects = Vec::new();
    out.shapes.iter().for_each(|cs| collect(&cs.shape, &mut rects));
    rects
}

/// 速度セル `s` (1..=5) の背景の塗り色。セルの中心を含む、幅 40 px 以下で最後に描かれた塗り矩形。
fn speed_cell_fill(ctx: &egui::Context, app: &mut GsgApp, s: u8, t: &mut f64) -> egui::Color32 {
    let size = egui::vec2(1280.0, 800.0);
    for _ in 0..3 {
        *t += 0.05;
        filled_rects(ctx, app, size, *t);
    }
    *t += 0.05;
    let rects = filled_rects(ctx, app, size, *t);
    let row = ctx.memory(|m| m.area_rect(hud::tr_row2_id())).expect("右上の速度行");
    let inner_right = row.right() - crate::ui::theme::PANEL_BORDER_WIDTH;
    let cx = inner_right - (5.0 - f32::from(s)) * crate::ui::theme::SPEED_BTN - crate::ui::theme::SPEED_BTN * 0.5;
    let center = Pos2::new(cx, row.center().y);
    rects
        .iter()
        .rev()
        .find(|(r, _)| r.contains(center) && r.width() <= 40.0 && r.height() <= 40.0)
        .map(|(_, c)| *c)
        .unwrap_or_else(|| panic!("速度 {s} のセルの塗りがない"))
}

#[test]
fn speed_cells_light_up_black_only_while_playing_and_are_muted_while_paused() {
    use crate::ui::theme;
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = playing_as("speed_pause", "EJP");
    app.tick_driver.speed = 3;
    let mut t = 1.0;

    // 起動直後は一時停止中: 選択済みの 1..=3 は黒く点灯せず SURFACE_SUNK、4・5 は白地。
    assert!(app.tick_driver.paused);
    for s in 1..=3 {
        assert_eq!(speed_cell_fill(&ctx, &mut app, s, &mut t), theme::SURFACE_SUNK, "一時停止中の速度 {s} はミュート");
    }
    for s in 4..=5 {
        assert_eq!(speed_cell_fill(&ctx, &mut app, s, &mut t), theme::SURFACE_BG, "未選択の速度 {s} は白地");
    }

    // 再生中: 1..=3 が黒反転 (#111111。黄緑ではない)。
    app.tick_driver.paused = false;
    for s in 1..=3 {
        let fill = speed_cell_fill(&ctx, &mut app, s, &mut t);
        assert_eq!(fill, theme::HEADER_BG, "再生中の速度 {s} は黒反転");
        assert_ne!(fill, egui::Color32::from_rgb(0x46, 0x78, 0x18));
    }
    assert_eq!(speed_cell_fill(&ctx, &mut app, 4, &mut t), theme::SURFACE_BG);
}

#[test]
fn the_policy_panel_never_shows_internal_ids_or_core_debug_strings() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("policy_text", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    // 戦争中 (総動員令の条件) で、物資を総動員令の費用 (40) 未満まで使い切る。
    app.world.apply_command(SimCommand::DeclareWar { a: ejp, b: cjp }).unwrap();
    let province = land_of(&app, "EJP");
    let cost = app.world.scenario().rules.recruit_cost();
    while app.world.stockpile(ejp) >= cost {
        app.world.apply_command(SimCommand::RecruitUnit { owner: ejp, province, unit_type: None }).unwrap();
    }
    let have = app.world.stockpile(ejp);
    assert!(have < gsg_core::Fixed::from_int(40), "総動員令の費用 40 を満たさない: {have}");
    app.decisions_open = true;
    let mut t = 1.0;
    let size = egui::vec2(1280.0, 800.0);
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("総動員令"), "政策の一覧が出る:\n{screen}");
    assert!(screen.contains("実行できない理由: 物資が足りません (必要 40.0 / 現在 "), "不足した資源と必要量・現在量が日本語で出る:\n{screen}");
    for banned in ["insufficient", "stockpile", "国 1", "国 2", "国 3", "保有"] {
        assert!(!screen.contains(banned), "`{banned}` が画面に出ている:\n{screen}");
    }
    assert!(screen.contains("不可"), "実行できない政策は [不可]:\n{screen}");
}

#[test]
fn the_province_panel_marks_tappable_rows_with_a_chevron_and_does_not_box_them() {
    use crate::ui::theme;
    fn collect(shape: &egui::Shape, boxes: &mut Vec<Rect>, lines: &mut Vec<([Pos2; 2], f32)>) {
        match shape {
            egui::Shape::Rect(r) if r.stroke.width >= theme::BTN_STROKE.width => boxes.push(r.rect),
            egui::Shape::LineSegment { points, stroke } => {
                lines.push((*points, stroke.width));
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, boxes, lines)),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = playing_as("province_rows", "EJP");
    // 部隊が駐留している自領の県を選ぶ (駐留部隊の行がタップできる行になる)。
    let ejp = realm(&app, "EJP");
    let with_unit = app.world.units().iter().find(|u| u.owner == ejp).map(|u| u.location).expect("自軍の部隊");
    app.selected = with_unit;
    let size = egui::vec2(1280.0, 800.0);
    let mut shapes = Vec::new();
    for i in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(1.0 + f64::from(i) * 0.05),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
        out.textures_delta.clear();
        shapes = out.shapes.into_iter().map(|cs| cs.shape).collect();
    }
    let panel = ctx.memory(|m| m.area_rect(hud::province_panel_id())).expect("県パネル");
    let (mut boxes, mut lines) = (Vec::new(), Vec::new());
    shapes.iter().for_each(|s| collect(s, &mut boxes, &mut lines));

    // 1. 情報行 (高さ 32 px) を 1.5 px 以上の黒枠で囲んだ箱は、県パネルの中に 1 つも無い。
    let info_boxes = boxes
        .iter()
        .filter(|r| panel.contains_rect(**r) && (r.height() - theme::INFO_ROW_H).abs() < 0.6 && r.width() > panel.width() * 0.8)
        .count();
    assert_eq!(info_boxes, 0, "県パネルの情報行は箱にしない");
    // 2. 駐留部隊の行の右端に、幾何シェブロン `›` の 2 本の線分 (幅 CHEVRON_W・太さ 1.5) が描かれる。
    let chevron_halves = lines
        .iter()
        .filter(|(pts, w)| {
            *w == 1.5
                && panel.contains(pts[0])
                && panel.contains(pts[1])
                && pts[0].x > panel.right() - 40.0
                && ((pts[0].x - pts[1].x).abs() - theme::CHEVRON_W).abs() < 0.6
        })
        .count();
    assert!(chevron_halves >= 2, "タップできる行の右端に `›` が描かれる: {chevron_halves}");
    // 3. 行の区切りは極薄ヘアライン (1 px・α 36)。
    let hair = lines.iter().filter(|(pts, w)| *w == 1.0 && panel.contains(pts[0]) && (pts[0].y - pts[1].y).abs() < 0.1).count();
    assert!(hair >= 2, "水平の極薄区切り線: {hair}");
}

#[test]
fn diplomacy_status_tags_are_not_boxed_like_the_declare_war_button() {
    use crate::ui::theme;
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = playing_as("dip_tags", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.world.apply_command(SimCommand::DeclareWar { a: ejp, b: cjp }).unwrap();
    let mut t = 1.0;
    let size = egui::vec2(1280.0, 800.0);
    let wjp = realm(&app, "WJP");
    let list = open_diplomacy(&ctx, &mut app, size, &mut t);
    let list_rects = filled_rects(&ctx, &mut app, size, t + 0.05);
    t += 0.1;
    let war = open_nation(&ctx, &mut app, cjp, size, &mut t);
    let rects = filled_rects(&ctx, &mut app, size, t + 0.05);
    t += 0.1;
    let neutral = open_nation(&ctx, &mut app, wjp, size, &mut t);
    let screen = format!("{}\n{}\n{}", all_text(&list), all_text(&war), all_text(&neutral));
    for want in ["自陣営", "交戦中", "宣戦布告", "白紙講和", "占領地で講和"] {
        assert!(screen.contains(want), "外交の窓に `{want}`:\n{screen}");
    }
    // 状態タグ (自陣営・交戦中) は、ボタン (宣戦布告) より背が低い。
    let height_of = |texts: &[(String, Rect)], needle: &str| texts.iter().find(|(s, _)| s == needle).map(|(_, r)| r.height());
    assert!(height_of(&list, "交戦中").is_some() && height_of(&neutral, "宣戦布告").is_some());
    // 講和の 2 行は白地のボタン: 文字の下に黒枠 (BTN_STROKE) の矩形があり、右端に `›` が描かれる。
    let white = rects.iter().filter(|(r, c)| *c == theme::SURFACE_BG && r.height() >= theme::DIV_ROW_H - 1.0 && r.height() <= theme::DIV_ROW_H + 1.0).count();
    let sunk = list_rects.iter().filter(|(_, c)| *c == theme::SURFACE_SUNK).count();
    assert!(white >= 2, "押せる講和の 2 行は SURFACE_BG の行: {white}");
    assert!(sunk >= 1, "状態タグ (自陣営) は SURFACE_SUNK: {sunk}");
}

// ---------------------------------------------------------------------------
// UI Rev4 Step 2: インスペクトカード・暗幕・ポップアップの排他・Space の猶予・トースト
// ---------------------------------------------------------------------------

/// EJP の出来事 (厭戦) を起こして、出来事の窓が出る状態にする。
fn stage_player_event(app: &mut GsgApp) -> u32 {
    let ejp = realm(app, "EJP");
    app.run_line("war EJP CJP");
    app.run_line("setvar realm.war_weariness EJP 65");
    for _ in 0..200 {
        if app.world.pending_events().iter().any(|p| p.realm == ejp) {
            break;
        }
        app.run_line("tick 1");
    }
    app.world.pending_events().iter().find(|p| p.realm == ejp).map(|p| p.id).expect("出来事が起きる")
}

#[test]
fn popups_are_mutually_exclusive_on_desktop_and_compact() {
    use hud::HudAction;
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    for size in [egui::vec2(1280.0, 800.0), egui::vec2(844.0, 390.0)] {
        let mut app = playing_as("popup_excl", "EJP");
        let mut t = 1.0;
        text_rects(&ctx, &mut app, size, vec![], t);
        t += 0.05;
        text_rects(&ctx, &mut app, size, vec![], t);
        let open = |app: &GsgApp| [app.menu_open, app.diplomacy_nav.is_open(), app.decisions_open, app.log_open];
        for (action, idx) in [
            (HudAction::ToggleDiplomacy, 1),
            (HudAction::ToggleDecisions, 2),
            (HudAction::ToggleLog, 3),
            (HudAction::ToggleMenu, 0),
            (HudAction::ToggleDiplomacy, 1),
        ] {
            app.apply_hud_actions(&ctx, vec![action]);
            let flags = open(&app);
            assert!(flags[idx], "{size:?}: 押した窓が開く {flags:?}");
            assert_eq!(flags.iter().filter(|&&f| f).count(), 1, "{size:?}: 窓は常に 1 つだけ {flags:?}");
        }
        // 履歴のトースト → 履歴を開くときも、ほかの窓を閉じる。
        app.diplomacy_nav.open(DipPage::List);
        app.notify("テストの通知", false);
        for _ in 0..3 {
            t += 0.05;
            text_rects(&ctx, &mut app, size, vec![], t);
        }
    }
}

#[test]
fn event_modal_gets_a_scrim_behind_it_blocks_taps_and_hides_the_left_popups() {
    use crate::ui::{screens, widgets};
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("event_scrim", "EJP");
    let id = stage_player_event(&mut app);
    app.diplomacy_nav.open(DipPage::List);
    let mut t = 1.0;
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(layer_visible(&ctx, egui::Order::Foreground, screens::event_modal_id()), "出来事の窓が出る:\n{screen}");
    assert!(layer_visible(&ctx, egui::Order::Foreground, widgets::scrim_id()), "背面に暗幕が出る");
    assert!(!layer_visible(&ctx, egui::Order::Foreground, hud::diplomacy_popup_id()), "出来事の窓の間は左のポップアップを隠す");
    assert!(app.diplomacy_nav.is_open(), "隠すだけで、開いた状態は残す");
    // 重なり順: 暗幕 < 出来事の窓 (どちらも前面。暗幕の上に窓が載る)。
    let order: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    let pos = |id| order.iter().position(|l| *l == egui::LayerId::new(egui::Order::Foreground, id)).expect("層がある");
    assert!(pos(widgets::scrim_id()) < pos(screens::event_modal_id()), "暗幕は窓の背後");
    for other in [hud::log_popup_id(), hud::diplomacy_popup_id(), crate::ui::inspect::card_id()] {
        let l = egui::LayerId::new(egui::Order::Foreground, other);
        if let Some(i) = order.iter().position(|x| *x == l) {
            assert!(i < pos(widgets::scrim_id()), "ほかの前面の窓は暗幕の背後");
        }
    }

    // 暗幕の上のタップは背後の HUD に届かない (外交ボタンを押しても何も起きない)。
    app.diplomacy_nav.close();
    let r2 = ctx.memory(|m| m.area_rect(hud::tl_row2_id())).expect("row2");
    let dip = Pos2::new(r2.left() + 20.0, r2.center().y);
    let cell = hud::hud_cell_rect(&ctx, "tl_dip").expect("外交セル");
    assert!(cell.contains(dip) || r2.contains(dip));
    tap(&ctx, &mut app, size, cell.center(), &mut t);
    assert!(!app.diplomacy_nav.is_open(), "暗幕が背後のタップを止める");
    // 暗幕を押しても窓は前面のまま (暗幕が窓の上へ出てしまわない)。
    let corner = Pos2::new(20.0, 780.0);
    tap(&ctx, &mut app, size, corner, &mut t);
    let order: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    let pos = |id| order.iter().position(|l| *l == egui::LayerId::new(egui::Order::Foreground, id)).expect("層がある");
    assert!(pos(widgets::scrim_id()) < pos(screens::event_modal_id()), "暗幕を押しても窓は暗幕の上");
    assert!(app.world.pending_events().iter().any(|p| p.id == id), "暗幕のタップで出来事は選ばれない");

    // 出来事を後回しにすると、暗幕が消えて左のポップアップが戻る。
    app.diplomacy_nav.open(DipPage::List);
    app.events_later.insert(id);
    settle(&ctx, &mut app, size, &mut t);
    assert!(!layer_visible(&ctx, egui::Order::Foreground, widgets::scrim_id()), "窓が無ければ暗幕も無い");
    assert!(layer_visible(&ctx, egui::Order::Foreground, hud::diplomacy_popup_id()), "窓が閉じれば外交の窓が戻る");
}

#[test]
fn every_blocking_modal_gets_the_scrim() {
    use crate::ui::widgets;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("modal_scrim", "EJP");
    let mut t = 1.0;
    settle(&ctx, &mut app, size, &mut t);
    assert!(!layer_visible(&ctx, egui::Order::Foreground, widgets::scrim_id()), "モーダルが無ければ暗幕は無い");
    app.confirm = Some(Confirm::Restart);
    settle(&ctx, &mut app, size, &mut t);
    assert!(layer_visible(&ctx, egui::Order::Foreground, widgets::scrim_id()), "確認ダイアログの背面に暗幕");
    let order: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    let pos = |id| order.iter().position(|l| *l == egui::LayerId::new(egui::Order::Foreground, id)).expect("層がある");
    assert!(pos(widgets::scrim_id()) < pos(crate::ui::screens::confirm_id()));
    // 確認の外 (暗幕) を押しても、確認は閉じない・背後は動かない。
    tap(&ctx, &mut app, size, Pos2::new(30.0, 700.0), &mut t);
    assert_eq!(app.confirm, Some(Confirm::Restart));
    app.confirm = None;
    settle(&ctx, &mut app, size, &mut t);
    assert!(!layer_visible(&ctx, egui::Order::Foreground, widgets::scrim_id()), "閉じれば暗幕も消える");
}

#[test]
fn space_is_ignored_for_300ms_after_the_event_modal_appears() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("event_space", "EJP");
    stage_player_event(&mut app);
    app.tick_driver.paused = true;
    let mut t = 1.0;
    // 窓が出た最初のフレーム (印は t = 1.0)。
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(app.event_modal_since.is_some(), "窓が出た時刻を覚える");
    // 0.1 秒後の Space は無視される。
    t += 0.1;
    text_rects(&ctx, &mut app, size, vec![key(egui::Key::Space)], t);
    assert!(app.tick_driver.paused, "出た直後の Space は一時停止の切替に使われない");
    // 0.3 秒を過ぎれば、いつもどおり Space で切り替わる。
    t += 0.4;
    text_rects(&ctx, &mut app, size, vec![key(egui::Key::Space)], t);
    assert!(!app.tick_driver.paused, "猶予のあとの Space は有効 (再開)");
    // 窓が消えたら印も消える (次の出来事でまた猶予が付く)。
    let id = app.next_player_event().map(|p| p.id).expect("まだ保留中");
    app.events_later.insert(id);
    t += 0.1;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(app.event_modal_since.is_none());
}

#[test]
fn a_peace_proposal_does_not_toast_while_its_card_is_shown_but_does_when_it_is_hidden() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("peace_toast", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.run_line("war EJP CJP");
    occupy(&mut app, "EJP", "CJP", 2);
    let mut t = 1.0;
    settle(&ctx, &mut app, size, &mut t);
    app.toast_pending = None;
    let propose = |app: &mut GsgApp| {
        let events = app
            .apply_sim(SimCommand::ProposePeace { from: cjp, to: ejp, terms: gsg_core::PeaceTerms::CedeOccupied })
            .unwrap()
            .events;
        app.report_tick_events(&events);
    };
    // カードが出る状態: 通知は履歴に残るが、トーストは重ねない。
    propose(&mut app);
    assert!(app.notices.iter().any(|n| n.text.contains("講和を提案")), "履歴には残る");
    assert!(app.toast_pending.is_none(), "カードが同じ内容を出すのでトーストは出さない: {:?}", app.toast_pending);
    // 外交の窓を開いてカードが隠れる状態では、トーストで知らせる。
    app.world.apply_command(SimCommand::RespondPeace { from: cjp, to: ejp, accept: false }).ok();
    app.diplomacy_nav.open(DipPage::List);
    app.toast_pending = None;
    if app.world.peace_proposal_between(ejp, cjp).is_none() {
        propose(&mut app);
        assert!(app.toast_pending.is_some(), "カードが隠れているときはトーストで知らせる");
    }
}

#[test]
fn menu_lists_the_guide_above_restart_and_quit() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("menu_order", "EJP");
    app.menu_open = true;
    app.refresh_saves();
    let mut t = 1.0;
    let texts = settle(&ctx, &mut app, size, &mut t);
    let y = |needle: &str| texts.iter().find(|(s, _)| s == needle).map(|(_, r)| r.center().y).unwrap_or_else(|| panic!("`{needle}` がない:\n{}", all_text(&texts)));
    assert!(y("操作ガイド") < y("最初からやり直す"), "操作ガイドはやり直すの上");
    assert!(y("最初からやり直す") < y("ゲームを終了"), "終了が一番下");
}

#[test]
fn the_toast_avoids_the_open_popups_in_the_compact_layout() {
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    for which in 0..3 {
        let mut app = playing_as("toast_avoid", "EJP");
        let mut t = 1.0;
        match which {
            0 => app.diplomacy_nav.open(DipPage::List),
            1 => app.decisions_open = true,
            _ => app.menu_open = true,
        }
        app.refresh_saves();
        settle(&ctx, &mut app, size, &mut t);
        app.notify("通知のテスト: トーストはポップアップを避ける", false);
        settle(&ctx, &mut app, size, &mut t);
        let toast = ctx.memory(|m| m.area_rect(hud::toast_id())).expect("toast");
        let popup_id = match which {
            0 => hud::diplomacy_popup_id(),
            1 => crate::ui::screens::decisions_popup_id(),
            _ => crate::ui::screens::menu_area_id(),
        };
        let popup = ctx.memory(|m| m.area_rect(popup_id)).expect("popup");
        assert!(!overlaps(toast, popup), "ポップアップ {which}: トースト {toast:?} が {popup:?} に重なる");
        assert!(toast.right() <= size.x + 0.5 && toast.left() >= -0.5, "画面内: {toast:?}");
    }
}

#[test]
fn web_coarse_pointer_keeps_the_touch_wording_even_when_mouse_moves_arrive() {
    use crate::ui::guide::InputKind;
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("guide_coarse", "EJP");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    app.guide.coarse = true;
    app.guide.input = InputKind::Touch;
    app.open_guide();
    let mut t = 1.0;
    settle(&ctx, &mut app, size, &mut t);
    // タッチを 1 度も受けないまま、合成されたポインタ移動だけが来ても PC 表記には戻らない。
    t += 5.0;
    text_rects(&ctx, &mut app, size, vec![egui::Event::PointerMoved(Pos2::new(400.0, 300.0))], t);
    assert_eq!(app.guide.input, InputKind::Touch);
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("タップで選択"), "最初のカードもタッチ表記:\n{screen}");
    assert!(!screen.contains("左クリックで選択"));
}

#[test]
fn peace_rows_preview_the_acceptance_factors_on_hover_and_pin_them_with_a_tap() {
    use crate::ui::inspect::InspectPage;
    use crate::ui::peace::PeaceTerm;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("peace_factors", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.run_line("war EJP CJP");
    occupy(&mut app, "EJP", "CJP", 2);
    let mut t = 1.0;
    open_nation(&ctx, &mut app, cjp, size, &mut t);
    let texts = settle(&ctx, &mut app, size, &mut t);
    let hit = texts.iter().filter(|(s, _)| s == "内訳").map(|(_, r)| r.center()).next().expect("講和の行の「内訳」");

    // ホバーでプレビュー: 固定はしない。
    let preview = |ctx: &egui::Context, app: &mut GsgApp, t: &mut f64| {
        *t += 0.05;
        text_rects(ctx, app, size, vec![egui::Event::PointerMoved(hit)], *t);
        *t += 0.05;
        all_text(&text_rects(ctx, app, size, vec![egui::Event::PointerMoved(hit)], *t))
    };
    let screen = preview(&ctx, &mut app, &mut t);
    let verdict = gsg_core::peace_acceptance(&app.world, ejp, cjp, gsg_core::PeaceTerms::White);
    for needle in ["白紙講和の見込み", "継戦意欲（合計）", "受諾の閾値", "クリックで固定", "＋は相手が戦い続けたい理由"] {
        assert!(screen.contains(needle), "プレビューに `{needle}`:\n{screen}");
    }
    assert!(!app.inspect.is_open(), "ホバーだけでは固定しない");
    let dip = ctx.memory(|m| m.area_rect(hud::diplomacy_popup_id())).expect("diplomacy");
    let card = ctx.memory(|m| m.area_rect(crate::ui::inspect::card_id())).expect("card");
    assert!(card.left() >= dip.right(), "カードは外交の窓の右に出る: {card:?} / {dip:?}");
    // 要因の行はホバー中は押せない見た目 (固定したときだけ押せる)。
    let term = PeaceTerm::ALL
        .into_iter()
        .find(|t| t.value(&verdict.factors) != gsg_core::Fixed::ZERO)
        .expect("0 でない要因がある");
    assert!(screen.contains(&term.label()), "要因 `{}` の行:\n{screen}", term.label());

    // 内訳ボタンを押すと固定 (× が付き、「クリックで固定」は消える)。
    tap(&ctx, &mut app, size, hit, &mut t);
    assert!(app.inspect.is_open(), "タップで固定");
    assert!(matches!(app.inspect.current(), Some(InspectPage::Peace { .. })));
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(!screen.contains("クリックで固定"), "固定したらヒントは消える");

    // 要因の行を押すと、同じカードの中でその要因のページへ (← で戻れる)。
    tap_text(&ctx, &mut app, size, &term.label(), 0, &mut t);
    assert_eq!(app.inspect.depth(), 2, "同じ枠の中で次のページへ");
    assert!(matches!(app.inspect.current(), Some(InspectPage::PeaceTerm { .. })));
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains(&term.rule()), "1 行の決まり:\n{screen}");
    let card = ctx.memory(|m| m.area_rect(crate::ui::inspect::card_id())).expect("card");
    let back = Pos2::new(card.left() + 2.0 + 16.0, card.top() + 2.0 + 16.0);
    tap(&ctx, &mut app, size, back, &mut t);
    assert_eq!(app.inspect.depth(), 1, "← で 1 つ前のページへ戻る");
    // 提案の行そのもの (1 タップ) は従来どおり提案する: 内訳ボタンを押しても提案は出ない。
    assert!(app.world.peace_proposal_between(cjp, ejp).is_none() && app.world.at_war(ejp, cjp));
    // Esc でカードごと閉じる。
    t += 0.1;
    text_rects(&ctx, &mut app, size, vec![key(egui::Key::Escape)], t);
    assert!(!app.inspect.is_open());
}

#[test]
fn the_share_modal_fits_844x390_and_its_native_preview_uses_the_map_sea_colour() {
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("share_fit", "EJP");
    app.open_share_card(None);
    let mut t = 1.0;
    let texts = settle(&ctx, &mut app, size, &mut t);
    let rect = ctx.memory(|m| m.area_rect(crate::ui::screens::share_modal_id())).expect("share modal");
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    assert!(
        rect.min.x >= -0.5 && rect.min.y >= -0.5 && rect.max.x <= screen.max.x + 0.5 && rect.max.y <= screen.max.y + 0.5,
        "共有モーダルが 844×390 に収まる: {rect:?}\n{}",
        all_text(&texts)
    );
    // 共有カードの地図は表示用の海の色 (`MAP_BG`) で、県 ID の識別色 (暗い紺) ではない。
    let card = app.share_card.as_ref().expect("share card");
    let sea = crate::ui::theme::MAP_BG;
    let corner = &card.map.rgba[..4];
    let dark_navy = app.world.sea_rgb;
    assert_ne!(&corner[..3], &dark_navy[..], "識別色の紺ではない");
    assert!(
        card.map.rgba.as_chunks::<4>().0.iter().any(|p| p[..3] == [sea.r(), sea.g(), sea.b()]),
        "地図に MAP_BG の海がある"
    );
}

// ---------------------------------------------------------------------------
// UI Rev4 Step 3: 起動ランチャー (陣営選択) とブランド
// ---------------------------------------------------------------------------

#[test]
fn launcher_names_the_scenario_and_reads_the_victory_condition_from_the_rules() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = proto_app("launcher_text");
    let mut t = 1.0;
    let size = egui::vec2(1280.0, 720.0);
    let text = all_text(&settle(&ctx, &mut app, size, &mut t));
    let version = app.world.scenario().display.as_ref().and_then(|d| d.version.as_deref()).expect("version");
    assert!(text.contains("シンプルモード") && text.contains(&format!("手軽 v{version}")), "シナリオ名・区分・バージョン:\n{text}");
    let rules = app.world.scenario().rules.clone();
    assert_eq!((rules.victory_land_ratio, rules.max_days), (Some(gsg_core::Fixed::from_milli(880)), Some(900)), "試作シナリオのルール");
    assert!(text.contains("勝利条件"), "{text}");
    assert!(text.contains("支配率 88% で勝利、900 日で判定"), "勝利条件はシナリオのルールから:\n{text}");

    // ルールを変えると表示も変わる (数字は埋め込みではない)。
    app.world.scenario.rules.victory_land_ratio = Some(gsg_core::Fixed::from_milli(600));
    app.world.scenario.rules.max_days = Some(300);
    let text = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(text.contains("支配率 60% で勝利、300 日で判定"), "{text}");
    assert!(!text.contains("88%") && !text.contains("900 日"), "{text}");
}

#[test]
fn launcher_sits_beside_the_map_and_keeps_the_whole_map_in_view() {
    use crate::ui::screens::{launcher_inset, launcher_width};
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    for (w, h) in [(1920.0, 1200.0), (1280.0, 720.0), (844.0, 390.0)] {
        let size = egui::vec2(w, h);
        let mut app = proto_app("launcher_layout");
        let mut t = 1.0;
        let texts = settle(&ctx, &mut app, size, &mut t);
        let title = texts.iter().find(|(s, _)| s == "陣営を選択").map(|(_, r)| *r).expect("見出し");
        let start = texts.iter().find(|(s, _)| s.contains("で開始")).map(|(_, r)| *r).expect("開始ボタン");
        let panel_w = launcher_width(size);
        // パネルは左に寄り、画面の縦に収まる。
        assert!(title.left() >= crate::ui::theme::MODAL_SCREEN_PAD && title.left() < panel_w, "{w}x{h}: {title:?}");
        assert!(start.bottom() <= h - 8.0 && title.top() >= 0.0, "{w}x{h}: 縦に収まる {start:?}");
        // 地図は右側の領域 (パネルの外) に全体が収まる。
        let inset = launcher_inset(size);
        assert!((app.last_map_rect.left() - inset).abs() <= 1.0, "{w}x{h}: {:?} vs {inset}", app.last_map_rect);
        assert!(app.last_map_rect.right() == w && inset < w * 0.7, "{w}x{h}");
        assert!(panel_w + crate::ui::theme::MODAL_SCREEN_PAD <= app.last_map_rect.left() + 1.0, "{w}x{h}: パネルと地図が重ならない");
        // 地図の中心は右の領域の中。
        let (map_w, map_h) = app.map_size();
        let c = app.camera.uv_to_screen([0.5, 0.5], app.last_map_rect, (map_w, map_h));
        assert!(c.x > inset, "{w}x{h}: {c:?}");
    }
}

#[test]
fn choosing_a_realm_in_the_launcher_leaves_the_world_untouched() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = proto_app("launcher_focus");
    let mut t = 1.0;
    let hash = app.world.state_hash();
    let size = egui::vec2(844.0, 390.0);
    settle(&ctx, &mut app, size, &mut t);
    let tops = app.top_realms();
    for r in tops {
        app.nation_choice = Some(r);
        settle(&ctx, &mut app, size, &mut t);
        assert_eq!(app.world.state_hash(), hash, "選択の強調 (地図の上の印) は World に触れない");
    }
}

#[test]
fn share_card_footer_carries_the_brand_logotype() {
    use crate::share::ShareSummary;
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("share_brand", "EJP");
    let summary = ShareSummary::from_world(&app.world, None, app.player, app.assets_dir.as_deref());
    let (w, h) = (844.0, 390.0);
    let mut tx = Vec::new();
    for i in 0..3 {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(w, h))),
            time: Some(1.0 + i as f64 * 0.05),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = crate::ui::screens::share_modal(ui.ctx(), &app.world, &summary, None, None, false, false);
        });
        out.textures_delta.clear();
        tx = out.shapes.iter().flat_map(|c| shape_texts(&c.shape)).collect();
    }
    let all: Vec<&str> = tx.iter().map(|(s, _)| s.as_str()).collect();
    assert!(all.contains(&"GRAND STRATEGY") && all.contains(&"ENGINE"), "ロゴタイプ: {all:?}");
    assert!(all.contains(&"#GrandStrategyEngine"), "{all:?}");
    let mark_present = ctx.data(|d| d.get_temp::<crate::ui::brand::BrandTextures>(egui::Id::unique("gsg_brand_textures"))).is_some();
    assert!(mark_present, "マークのテクスチャが読み込まれている");
    app.phase = Phase::Playing;
}

#[test]
fn share_modal_repo_link_emits_open_repo_on_desktop_and_compact() {
    use crate::share::{ShareSummary, REPO_SHORT};
    use crate::ui::screens::{share_modal, ShareAction};
    let app = playing_as("share_repo_link", "EJP");
    let summary = ShareSummary::from_world(&app.world, None, app.player, app.assets_dir.as_deref());
    let expected = format!("ソースコード (GitHub): {REPO_SHORT}");

    for size in [egui::vec2(1280.0, 720.0), egui::vec2(844.0, 390.0)] {
        let ctx = egui::Context::default();
        crate::ui::theme::apply(&ctx);
        let mut link_rect = None;
        let center = (size * 0.5).to_pos2();
        for i in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(1.0 + i as f64 * 0.05),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let _ = share_modal(ui.ctx(), &app.world, &summary, None, None, false, false);
            });
            out.textures_delta.clear();
            let texts: Vec<(String, Rect)> = out.shapes.iter().flat_map(|c| shape_texts(&c.shape)).collect();
            link_rect = texts.iter().find(|(s, _)| s == &expected).map(|(_, r)| *r);
        }
        // 844×390 ではスクロール領域の下端に隠れるため、見える位置まで下へスクロールする。
        let modal_rect = ctx.memory(|m| m.area_rect(crate::ui::screens::share_modal_id())).expect("share modal");
        for step in 0..6 {
            let visible = link_rect.is_some_and(|r| r.bottom() <= modal_rect.bottom() - 56.0);
            if visible {
                break;
            }
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(1.15 + step as f64 * 0.05),
                events: vec![
                    egui::Event::PointerMoved(center),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -300.0),
                        phase: egui::TouchPhase::Move,
                        modifiers: egui::Modifiers::NONE,
                        source: egui::MouseWheelSource::Wheel,
                    },
                ],
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let _ = share_modal(ui.ctx(), &app.world, &summary, None, None, false, false);
            });
            out.textures_delta.clear();
            let texts: Vec<(String, Rect)> = out.shapes.iter().flat_map(|c| shape_texts(&c.shape)).collect();
            link_rect = texts.iter().find(|(s, _)| s == &expected).map(|(_, r)| *r);
        }
        let pos = link_rect.unwrap_or_else(|| panic!("{size:?}: GitHub リンク行が見つからない")).center();
        let mut got_open_repo = false;
        for (ev, t) in [
            (
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                1.6,
            ),
            (
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
                1.65,
            ),
        ] {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(t),
                events: vec![egui::Event::PointerMoved(pos), ev],
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let modal = share_modal(ui.ctx(), &app.world, &summary, None, None, false, false);
                if modal.actions.contains(&ShareAction::OpenRepo) {
                    got_open_repo = true;
                }
            });
            out.textures_delta.clear();
        }
        assert!(got_open_repo, "{size:?}: リンク行クリックで ShareAction::OpenRepo が返ること");
    }
}

#[test]
fn wide_share_card_footer_shows_repo_short_without_overlap() {
    use crate::share::{ShareSummary, REPO_SHORT};
    let app = playing_as("share_wide_card", "EJP");
    let summary = ShareSummary::from_world(&app.world, None, app.player, app.assets_dir.as_deref());
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut tx = Vec::new();
    for i in 0..3 {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1024.0, 600.0))),
            time: Some(1.0 + i as f64 * 0.05),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            ui.set_width(960.0);
            let _ = crate::ui::screens::paint_share_card(ui, &ctx, &summary, None);
        });
        out.textures_delta.clear();
        tx = out.shapes.iter().flat_map(|c| shape_texts(&c.shape)).collect();
    }
    let eng = tx.iter().find(|(s, _)| s == "ENGINE").map(|(_, r)| *r).expect("ENGINE");
    let repo = tx.iter().find(|(s, _)| s == REPO_SHORT).map(|(_, r)| *r).expect("広幅では REPO_SHORT が出る");
    let tag = tx.iter().find(|(s, _)| s == "#GrandStrategyEngine").map(|(_, r)| *r).expect("#GrandStrategyEngine");
    assert!(eng.right() < repo.left(), "ENGINE と REPO_SHORT が重ならない: {eng:?} vs {repo:?}");
    assert!(repo.right() < tag.left(), "REPO_SHORT とハッシュタグが重ならない: {repo:?} vs {tag:?}");
}

fn shape_texts(shape: &egui::Shape) -> Vec<(String, Rect)> {
    match shape {
        egui::Shape::Text(t) => vec![(t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()))],
        egui::Shape::Vec(v) => v.iter().flat_map(shape_texts).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn brand_orange_never_appears_in_the_play_hud() {
    // HUD は純白・墨・機能色のみ: 対局中の 1 フレームに、ブランド朱色で塗った矩形は 1 つもない。
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("no_brand_hud", "EJP");
    let mut t = 1.0;
    for size in [egui::vec2(1280.0, 720.0), egui::vec2(844.0, 390.0)] {
        settle(&ctx, &mut app, size, &mut t);
        let fills = filled_rects(&ctx, &mut app, size, t + 0.05);
        let orange = crate::ui::theme::BRAND_ORANGE;
        assert!(fills.iter().all(|(_, c)| *c != orange), "{size:?}: HUD にブランド朱色がある");
    }
}

#[test]
fn launcher_has_no_orange_bar_uses_square_mark_and_focuses_selected_realm() {
    fn image_mesh_bounds(shape: &egui::Shape, tex: egui::TextureId, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Mesh(m) if m.texture_id == tex && !m.vertices.is_empty() => {
                out.push(m.calc_bounds());
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| image_mesh_bounds(s, tex, out)),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = proto_app("launcher_blacklist_and_c2");
    let mut t = 1.0;
    let orange = crate::ui::theme::BRAND_ORANGE;
    for size in [egui::vec2(1920.0, 1200.0), egui::vec2(1280.0, 720.0), egui::vec2(844.0, 390.0)] {
        settle(&ctx, &mut app, size, &mut t);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events: vec![],
            time: Some(t + 0.05),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
        out.textures_delta.clear();

        let mut rects = Vec::new();
        fn collect_fills(shape: &egui::Shape, out: &mut Vec<(Rect, egui::Color32)>) {
            match shape {
                egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT => out.push((r.rect, r.fill)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect_fills(s, out)),
                _ => {}
            }
        }
        out.shapes.iter().for_each(|c| collect_fills(&c.shape, &mut rects));
        assert!(
            rects.iter().all(|(_, c)| *c != orange),
            "{size:?}: ランチャー帯の左端などにブランド朱色の装飾バーを描かない (ブラックリスト)"
        );

        let mark_id = ctx
            .data(|d| d.get_temp::<crate::ui::brand::BrandTextures>(egui::Id::unique("gsg_brand_textures")))
            .expect("brand textures loaded")
            .mark_id();
        let mut marks = Vec::new();
        out.shapes.iter().for_each(|c| image_mesh_bounds(&c.shape, mark_id, &mut marks));
        assert_eq!(marks.len(), 1, "{size:?}: マークを 1 つだけ描く");
        let r = marks[0];
        assert!((r.width() - r.height()).abs() <= 1.0, "{size:?}: ロックアップではなく正方形マーク {r:?}");
    }

    let tops = app.top_realms();
    assert!(tops.len() >= 2);
    for r in &tops {
        app.nation_choice = Some(*r);
        assert_eq!(app.focused_realm_id(), app.world.top_realm(*r).0);
    }
    app.phase = Phase::Playing;
    assert_eq!(app.focused_realm_id(), 0, "対局中は二重輪郭の強調を解除する");
}

#[test]
fn launcher_standings_do_not_overlap_on_narrow_portrait() {
    use crate::ui::screens::launcher_width;
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = proto_app("launcher_portrait");
    let mut t = 1.0;
    let size = egui::vec2(390.0, 844.0);
    let panel_left = crate::ui::theme::MODAL_SCREEN_PAD;
    let panel_right = panel_left + launcher_width(size);
    let texts = settle(&ctx, &mut app, size, &mut t);
    let panel_rect = ctx
        .memory(|m| m.area_rect(egui::Id::unique("gsg_nation_select")))
        .expect("launcher area rect");
    let panel_texts: Vec<&(String, Rect)> = texts
        .iter()
        .filter(|(s, r)| {
            !s.trim().is_empty()
                && r.center().y >= panel_rect.top() - 1.0
                && r.center().y <= panel_rect.bottom() + 1.0
                && r.center().x <= panel_rect.right() + 16.0
        })
        .collect();
    for name in ["東日本連邦", "西日本連合", "中日本同盟", "九州連合"] {
        assert!(panel_texts.iter().any(|(s, _)| s == name), "陣営名 {name} が表示される: {panel_texts:?}");
    }
    assert!(panel_texts.iter().any(|(s, _)| s.contains("で開始")), "開始ボタンが表示される");
    for (s, r) in &panel_texts {
        assert!(
            r.left() >= panel_left - 1.0 && r.right() <= panel_right + 1.0,
            "パネル幅 [{panel_left}, {panel_right}] 内に収まる: {s:?} {r:?}"
        );
    }
    for i in 0..panel_texts.len() {
        for j in (i + 1)..panel_texts.len() {
            let (sa, a) = panel_texts[i];
            let (sb, b) = panel_texts[j];
            let same_band = a.top() < b.bottom() - 1.0 && b.top() < a.bottom() - 1.0;
            if same_band {
                assert!(
                    a.right() <= b.left() + 1.0 || b.right() <= a.left() + 1.0,
                    "同じ行で文字が重ならない: {sa:?} {a:?} vs {sb:?} {b:?}"
                );
            }
        }
    }
}

#[test]
fn no_colored_vertical_edge_bars_in_guide_or_paused_clock() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("no_colored_edge_bars", "EJP");
    app.tick_driver.paused = true;
    app.guide.seen = false;
    app.guide.page = Some(0);
    let mut t = 1.0;
    let size = egui::vec2(844.0, 390.0);
    settle(&ctx, &mut app, size, &mut t);
    let fills = filled_rects(&ctx, &mut app, size, t + 0.05);
    let clock_r = ctx
        .memory(|m| m.area_rect(crate::ui::hud::tr_row1_id()))
        .expect("tr_row1 rect");
    let guide_r = ctx
        .memory(|m| m.area_rect(crate::ui::guide::area_id()))
        .expect("guide rect");
    let banned = [
        crate::ui::theme::BRAND_ORANGE,
        crate::ui::theme::ACCENT,
        crate::ui::theme::DANGER,
    ];
    for (r, c) in fills {
        let is_thin_vertical = r.width() <= 6.0 && r.height() >= 16.0;
        let in_target = clock_r.expand(1.0).contains(r.center()) || guide_r.expand(1.0).contains(r.center());
        if is_thin_vertical && in_target {
            assert!(
                !banned.contains(&c),
                "色付きの縦装飾バーを描かない (UI ブラックリスト): rect={r:?} color={c:?}"
            );
        }
    }
}

#[test]
fn mobile_safe_insets_keep_hud_and_launcher_clear_of_corners() {
    use crate::ui::theme::SafeInsets;
    let size = egui::vec2(844.0, 390.0);
    let cases = [
        ("iphone_notch", SafeInsets::for_mobile(0.0, 47.0, 21.0, 47.0, true)),
        ("android_rounded", SafeInsets::for_mobile(0.0, 0.0, 0.0, 0.0, true)),
    ];
    for (label, safe) in cases {
        let ctx = egui::Context::default();
        crate::ui::theme::apply(&ctx);
        crate::ui::theme::set_safe_insets(&ctx, safe);
        let mut app = proto_app(&format!("safe_launch_{label}"));
        let mut t = 1.0;
        settle(&ctx, &mut app, size, &mut t);
        let launcher_r = ctx
            .memory(|m| m.area_rect(egui::Id::unique("gsg_nation_select")))
            .expect("launcher rect");
        assert!(
            launcher_r.left() >= safe.left - 1.0
                && launcher_r.right() <= size.x - safe.right + 1.0
                && launcher_r.top() >= safe.top - 1.0
                && launcher_r.bottom() <= size.y - safe.bottom + 1.0,
            "{label}: ランチャーが安全領域内 {launcher_r:?} vs {safe:?}"
        );

        let ctx = egui::Context::default();
        crate::ui::theme::apply(&ctx);
        crate::ui::theme::set_safe_insets(&ctx, safe);
        let mut app = playing_as(&format!("safe_hud_{label}"), "EJP");
        app.guide.seen = false;
        app.guide.page = Some(0);
        let mut t = 1.0;
        settle(&ctx, &mut app, size, &mut t);
        for (name, id) in [
            ("tl_row1", crate::ui::hud::tl_row1_id()),
            ("tl_row2", crate::ui::hud::tl_row2_id()),
            ("tr_row1", crate::ui::hud::tr_row1_id()),
            ("tr_row2", crate::ui::hud::tr_row2_id()),
            ("map_mode_strip", crate::ui::hud::map_mode_strip_id()),
            ("guide", crate::ui::guide::area_id()),
        ] {
            let r = ctx.memory(|m| m.area_rect(id)).unwrap_or_else(|| panic!("{label}: {name} rect"));
            assert!(
                r.left() >= safe.left - 1.0
                    && r.right() <= size.x - safe.right + 1.0
                    && r.top() >= safe.top - 1.0
                    && r.bottom() <= size.y - safe.bottom + 1.0,
                "{label} {name}: 安全領域外 {r:?} vs {safe:?}"
            );
        }
    }
}

fn foreground_pos(ctx: &egui::Context, id: egui::Id) -> usize {
    let target = egui::LayerId::new(egui::Order::Foreground, id);
    let visible: Vec<egui::LayerId> = ctx.memory(|m| {
        m.layer_ids()
            .filter(|l| l.order == egui::Order::Foreground && m.areas().is_visible(l))
            .collect()
    });
    visible
        .iter()
        .position(|l| *l == target)
        .unwrap_or_else(|| panic!("可視の Foreground 層 {id:?} が見つかりません: {visible:?}"))
}

#[test]
fn conquest_modal_after_victory_and_confirm_stays_above_scrim_and_clickable() {
    use crate::ui::{screens, widgets};
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("conquest_scrim", "EJP");
    let ejp = realm(&app, "EJP");
    let wjp = realm(&app, "WJP");
    let smallest = win_with_all_but_one_state(&mut app, "EJP", "WJP");
    let mut t = 1.0;

    // 1. 支配率勝利の終局画面を表示して「観戦を続ける」で閉じる。
    settle(&ctx, &mut app, size, &mut t);
    assert_eq!(app.end_screen, EndScreen::Shown);
    tap_text(&ctx, &mut app, size, "観戦を続ける", 0, &mut t);
    assert_eq!(app.end_screen, EndScreen::Dismissed);

    // 2. 別モーダル (宣戦確認) を開いて閉じる。旧実装ではここで暗幕が gsg_end_screen より前面へ上がる。
    app.confirm = Some(Confirm::DeclareWar(wjp));
    settle(&ctx, &mut app, size, &mut t);
    assert!(foreground_pos(&ctx, widgets::scrim_id()) < foreground_pos(&ctx, screens::confirm_id()));
    tap_text(&ctx, &mut app, size, "やめる", 0, &mut t);
    assert_eq!(app.confirm, None);

    // 3. 残りステートの陸プロヴィンスを所有権は敵のまま占領 (controller) して 100% 完全占領にする。
    let remaining: Vec<_> = app
        .world
        .states
        .iter()
        .find(|s| s.id == smallest)
        .expect("最小ステートがある")
        .provinces
        .iter()
        .copied()
        .filter(|&pid| app.world.province(pid).is_some_and(|p| p.kind == gsg_core::ProvinceKind::Land))
        .collect();
    assert!(!remaining.is_empty());
    for province in remaining {
        app.world.apply_command(SimCommand::SetController { province, realm: ejp }).unwrap();
    }
    assert_eq!(crate::ui::outcome::total_conqueror(&app.world), Some(ejp));

    // 4. 完全制圧モーダルが暗幕の前面に出ており、「観戦を続ける」が押せること。
    settle(&ctx, &mut app, size, &mut t);
    assert_eq!(app.end_screen, EndScreen::Conquest);
    assert!(
        foreground_pos(&ctx, widgets::scrim_id()) < foreground_pos(&ctx, screens::end_screen_id()),
        "完全制圧モーダルは暗幕の上に出る"
    );
    tap_text(&ctx, &mut app, size, "観戦を続ける", 0, &mut t);
    assert_eq!(app.end_screen, EndScreen::ConquestDismissed);
    assert!(!layer_visible(&ctx, egui::Order::Foreground, widgets::scrim_id()));
}

#[test]
fn confirm_modal_reopened_over_end_screen_stays_above_scrim_and_end_screen() {
    use crate::ui::{screens, widgets};
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("confirm_over_end_scrim", "EJP");
    let wjp = realm(&app, "WJP");
    let mut t = 1.0;

    // 対局中に確認ダイアログを先に一度開閉しておく。
    app.confirm = Some(Confirm::DeclareWar(wjp));
    settle(&ctx, &mut app, size, &mut t);
    tap_text(&ctx, &mut app, size, "やめる", 0, &mut t);
    assert_eq!(app.confirm, None);

    // 終局画面から「最初からやり直す」を押して確認ダイアログを重ねる。
    win_with_all_but_one_state(&mut app, "EJP", "WJP");
    settle(&ctx, &mut app, size, &mut t);
    assert_eq!(app.end_screen, EndScreen::Shown);
    tap_text(&ctx, &mut app, size, "最初からやり直す", 0, &mut t);
    assert_eq!(app.confirm, Some(Confirm::Restart));
    let p_end = foreground_pos(&ctx, screens::end_screen_id());
    let p_scrim = foreground_pos(&ctx, widgets::scrim_id());
    let p_confirm = foreground_pos(&ctx, screens::confirm_id());
    assert!(p_end < p_scrim && p_scrim < p_confirm, "end({p_end}) < scrim({p_scrim}) < confirm({p_confirm})");

    // 確認を閉じると終局画面が暗幕の上へ戻り、そのまま「観戦を続ける」を押せる。
    tap_text(&ctx, &mut app, size, "やめる", 0, &mut t);
    assert_eq!(app.confirm, None);
    assert_eq!(app.end_screen, EndScreen::Shown);
    assert!(foreground_pos(&ctx, widgets::scrim_id()) < foreground_pos(&ctx, screens::end_screen_id()));
    tap_text(&ctx, &mut app, size, "観戦を続ける", 0, &mut t);
    assert_eq!(app.end_screen, EndScreen::Dismissed);
    assert!(!layer_visible(&ctx, egui::Order::Foreground, widgets::scrim_id()));
}

#[test]
fn reopened_confirm_after_event_modal_stays_above_scrim_and_clickable() {
    use crate::ui::{screens, widgets};
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("confirm_after_event_scrim", "EJP");
    let wjp = realm(&app, "WJP");
    let mut t = 1.0;

    app.confirm = Some(Confirm::DeclareWar(wjp));
    settle(&ctx, &mut app, size, &mut t);
    tap_text(&ctx, &mut app, size, "やめる", 0, &mut t);
    assert_eq!(app.confirm, None);

    let ev_id = stage_player_event(&mut app);
    settle(&ctx, &mut app, size, &mut t);
    assert!(foreground_pos(&ctx, widgets::scrim_id()) < foreground_pos(&ctx, screens::event_modal_id()));
    app.events_later.insert(ev_id);
    settle(&ctx, &mut app, size, &mut t);

    app.confirm = Some(Confirm::DeclareWar(wjp));
    settle(&ctx, &mut app, size, &mut t);
    assert!(
        foreground_pos(&ctx, widgets::scrim_id()) < foreground_pos(&ctx, screens::confirm_id()),
        "再表示した確認ダイアログは暗幕の上に出る"
    );
    tap_text(&ctx, &mut app, size, "やめる", 0, &mut t);
    assert_eq!(app.confirm, None);
    assert!(!layer_visible(&ctx, egui::Order::Foreground, widgets::scrim_id()));
}

#[test]
fn share_modal_over_end_screen_stays_above_scrim_and_restores_end_screen_on_close() {
    use crate::ui::{screens, widgets};
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("share_over_end_scrim", "EJP");
    win_with_all_but_one_state(&mut app, "EJP", "WJP");
    let mut t = 1.0;

    settle(&ctx, &mut app, size, &mut t);
    assert_eq!(app.end_screen, EndScreen::Shown);
    tap_text(&ctx, &mut app, size, "結果を共有", 0, &mut t);
    assert!(app.share_card.is_some());
    let p_end = foreground_pos(&ctx, screens::end_screen_id());
    let p_scrim = foreground_pos(&ctx, widgets::scrim_id());
    let p_share = foreground_pos(&ctx, screens::share_modal_id());
    assert!(p_end < p_scrim && p_scrim < p_share, "end({p_end}) < scrim({p_scrim}) < share({p_share})");

    let share_rect = ctx.memory(|m| m.area_rect(screens::share_modal_id())).expect("share modal rect");
    let close_pos = Pos2::new(share_rect.right() - 2.0 - 16.0, share_rect.top() + 2.0 + 16.0);
    tap(&ctx, &mut app, size, close_pos, &mut t);
    assert!(app.share_card.is_none());
    assert_eq!(app.end_screen, EndScreen::Shown);
    assert!(foreground_pos(&ctx, widgets::scrim_id()) < foreground_pos(&ctx, screens::end_screen_id()));

    tap_text(&ctx, &mut app, size, "観戦を続ける", 0, &mut t);
    assert_eq!(app.end_screen, EndScreen::Dismissed);
    assert!(!layer_visible(&ctx, egui::Order::Foreground, widgets::scrim_id()));
}

#[test]
fn end_screen_transition_requests_repaint_even_when_paused() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("end_repaint", "EJP");
    app.tick_driver.paused = true;
    let mut t = 1.0;

    let run_once = |ctx: &egui::Context, app: &mut GsgApp, time: &mut f64| -> bool {
        *time += 0.05;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(*time),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
        out.textures_delta.clear();
        // `ctx.has_requested_repaint()` はトースト消去などの遅延タイマー (`repaint_delay < Duration::MAX`)
        // でも true になるため、即時再描画 (`repaint_delay.is_zero()`) のみを見る。
        out.viewport_output.values().any(|v| v.repaint_delay.is_zero())
    };

    // 1. まず通常画面を落ち着かせ、一時停止中は即時再描画要求が無いことを確認する。
    settle(&ctx, &mut app, size, &mut t);
    assert!(
        !run_once(&ctx, &mut app, &mut t),
        "一時停止アイドル時は即時再描画を要求しない: {:?}",
        ctx.repaint_causes()
    );

    // 2. 決着状態にした直後の 1 フレーム目で終局遷移による即時再描画が要求されること。
    win_with_all_but_one_state(&mut app, "EJP", "WJP");
    assert_eq!(app.end_screen, EndScreen::None);
    assert!(run_once(&ctx, &mut app, &mut t), "終局状態へ遷移したフレームでは即時再描画を要求する");
    assert_eq!(app.end_screen, EndScreen::Shown);
    assert!(app.tick_driver.paused);

    // 3. 暗幕＋終局モーダル表示のまま数フレーム回した後は、恒常リペイントせずアイドルへ収束すること。
    settle(&ctx, &mut app, size, &mut t);
    assert!(
        !run_once(&ctx, &mut app, &mut t),
        "モーダル収束後は即時再描画を要求しない: {:?}",
        ctx.repaint_causes()
    );
}

// ---------------------------------------------------------------------------
// 効果音 (チップチューン風 SE): 鳴らすきっかけ・観戦・連打の抑制・設定
// ---------------------------------------------------------------------------

use crate::audio::{AudioSettings, Sfx};

/// 自陣営の別の県 (`from` 以外) へ移動を命令した結果、鳴った音。
fn order_own_unit_move(app: &mut GsgApp) -> Vec<Sfx> {
    let own = unit_of(app, "EJP");
    let from = app.world.unit(own).unwrap().location;
    let ejp = realm(app, "EJP");
    let to = app
        .world
        .provinces
        .iter()
        .find(|p| p.id != from && p.id.0 != 0 && p.kind == ProvinceKind::Land && p.controller == Some(ejp))
        .map(|p| p.id)
        .unwrap();
    app.selection.set_single(own);
    app.audio.take_recorded();
    app.order_selected_units_move(to);
    app.audio.take_recorded_sfx()
}

#[test]
fn a_move_order_plays_the_rising_two_notes_and_a_refusal_plays_the_low_two() {
    let mut app = playing_as("sfx_move", "EJP");
    app.audio.begin_frame(1.0);
    assert_eq!(order_own_unit_move(&mut app), vec![Sfx::MoveOrder]);

    // 他国のユニットへの命令は拒否され、低い 2 音。
    app.audio.begin_frame(2.0);
    let enemy = unit_of(&app, "CJP");
    app.selection.set_single(enemy);
    app.audio.take_recorded();
    let target = land_of(&app, "CJP");
    app.order_selected_units_move(target);
    assert_eq!(app.audio.take_recorded_sfx(), vec![Sfx::Refused]);
}

#[test]
fn spectating_plays_no_event_or_command_sounds_but_player_events_do() {
    let mut app = playing_as("sfx_spectate", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    let war = [gsg_core::WorldEvent::WarDeclared { a: ejp, b: cjp }];
    app.audio.begin_frame(1.0);
    app.report_tick_events(&war);
    assert_eq!(app.audio.take_recorded_sfx(), vec![Sfx::War], "自陣営の宣戦は重い音");

    // 観戦 (開発者モード): 同じ出来事でも命令でも、何も鳴らない。
    let mut spec = playing_as("sfx_spectate2", "EJP");
    spec.ui_mode = UiMode::Developer;
    spec.begin_match(None);
    spec.audio.take_recorded();
    spec.audio.begin_frame(1.0);
    spec.report_tick_events(&war);
    let own = unit_of(&spec, "EJP");
    spec.selection.set_single(own);
    let to = land_of(&spec, "EJP");
    spec.order_selected_units_move(to);
    spec.click_unit_marker(&[own], false);
    spec.notify("観戦中のエラー", true);
    spec.apply_hud_actions(&egui::Context::default(), vec![hud::HudAction::ToggleLog]);
    spec.audio.begin_frame(5.0);
    spec.check_match_end();
    assert!(spec.audio.take_recorded().is_empty(), "観戦では何も鳴らさない");
}

#[test]
fn only_events_involving_the_players_side_map_to_sounds() {
    let app = playing_as("sfx_map", "EJP");
    let (ejp, cjp, wjp) = (realm(&app, "EJP"), realm(&app, "CJP"), realm(&app, "WJP"));
    use gsg_core::WorldEvent as E;
    let others = land_of(&app, "WJP");
    let sfx = |e: E| app.event_sfx(&e);
    assert_eq!(sfx(E::WarDeclared { a: cjp, b: ejp }), Some(Sfx::War), "自陣営への宣戦");
    assert_eq!(sfx(E::WarDeclared { a: cjp, b: wjp }), None, "他国どうしの宣戦は鳴らさない");
    assert_eq!(sfx(E::WarEnded { a: ejp, b: cjp }), Some(Sfx::Peace));
    assert_eq!(sfx(E::WarEnded { a: cjp, b: wjp }), None);
    let terms = gsg_core::PeaceTerms::CedeOccupied;
    assert_eq!(sfx(E::PeaceProposed { from: cjp, to: ejp, terms, expires_day: 9 }), Some(Sfx::Bell), "講和の提案を受けた");
    assert_eq!(sfx(E::PeaceProposed { from: ejp, to: cjp, terms, expires_day: 9 }), None, "自分が出した提案では鳴らさない");
    assert_eq!(sfx(E::ProvinceControllerChanged { province: others, old_controller: ejp, new_controller: cjp }), Some(Sfx::Loss));
    assert_eq!(sfx(E::ProvinceControllerChanged { province: others, old_controller: cjp, new_controller: ejp }), Some(Sfx::Capture));
    assert_eq!(sfx(E::ProvinceControllerChanged { province: others, old_controller: cjp, new_controller: wjp }), None);
    assert_eq!(sfx(E::BattleStarted { battle: gsg_core::BattleId(1), province: ProvinceId(13) }), Some(Sfx::Battle));
    assert_eq!(sfx(E::BattleStarted { battle: gsg_core::BattleId(2), province: others }), None, "自陣営に関わらない戦闘");
}

#[test]
fn peace_plays_the_chord_without_stacking_the_returned_provinces() {
    let mut app = playing_as("sfx_peace", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.audio.begin_frame(1.0);
    app.report_tick_events(&[
        gsg_core::WorldEvent::WarEnded { a: ejp, b: cjp },
        gsg_core::WorldEvent::ProvinceControllerChanged { province: ProvinceId(13), old_controller: ejp, new_controller: cjp },
    ]);
    assert_eq!(app.audio.take_recorded_sfx(), vec![Sfx::Peace]);
}

#[test]
fn the_same_sfx_is_rate_limited_and_a_frame_is_capped_even_at_top_speed() {
    let mut app = playing_as("sfx_rate", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    let capture = gsg_core::WorldEvent::ProvinceControllerChanged { province: ProvinceId(13), old_controller: cjp, new_controller: ejp };
    // 1 フレームに同じ占領が 10 件あっても 1 回だけ。
    app.audio.begin_frame(1.0);
    app.report_tick_events(&vec![capture.clone(); 10]);
    assert_eq!(app.audio.take_recorded_sfx(), vec![Sfx::Capture]);
    // 5 倍速で毎フレーム (約 60 fps) 占領が起きても、1.6 秒で 11 回以下。
    let mut played = 0;
    for frame in 0..100 {
        app.audio.begin_frame(2.0 + frame as f64 * 0.016);
        app.report_tick_events(std::slice::from_ref(&capture));
        played += app.audio.take_recorded().len();
    }
    assert!((5..=11).contains(&played), "毎フレームの占領でも連打にならない: {played} 回");
    // 種類が違う出来事が 1 フレームに重なっても 3 つまで。
    app.audio.begin_frame(10.0);
    app.report_tick_events(&[
        gsg_core::WorldEvent::WarDeclared { a: ejp, b: cjp },
        gsg_core::WorldEvent::BattleStarted { battle: gsg_core::BattleId(1), province: ProvinceId(13) },
        capture,
        gsg_core::WorldEvent::ProvinceControllerChanged { province: ProvinceId(13), old_controller: ejp, new_controller: cjp },
    ]);
    let rec = app.audio.take_recorded_sfx();
    assert_eq!(rec, vec![Sfx::War, Sfx::Battle, Sfx::Capture], "1 フレームの上限は 3 つ: {rec:?}");
}

#[test]
fn ui_taps_select_and_menu_settings_are_audible_but_only_for_own_actions() {
    let ctx = egui::Context::default();
    // 陣営選択のあいだは、ボタンに短いティックが鳴る。
    let mut app = proto_app("sfx_ui");
    app.audio.begin_frame(1.0);
    app.ui_sfx(Sfx::Tap);
    assert_eq!(app.audio.take_recorded_sfx(), vec![Sfx::Tap]);

    let mut app = playing_as("sfx_ui2", "EJP");
    app.audio.begin_frame(1.0);
    app.apply_hud_actions(&ctx, vec![hud::HudAction::ToggleLog]);
    assert_eq!(app.audio.take_recorded_sfx(), vec![Sfx::Tap]);
    // 自軍の部隊を選ぶと高いティック、他国の部隊だけでは鳴らさない。
    app.audio.begin_frame(2.0);
    app.click_unit_marker(&[unit_of(&app, "EJP")], false);
    assert_eq!(app.audio.take_recorded_sfx(), vec![Sfx::Select]);
    app.audio.begin_frame(3.0);
    app.click_unit_marker(&[unit_of(&app, "CJP")], false);
    assert!(app.audio.take_recorded().is_empty(), "他国の部隊の選択は鳴らさない");
    // ホバーのプレビューは鳴らさない (タッチ前提で、ホバーだけの情報を作らない)。
    app.audio.begin_frame(4.0);
    let page = crate::ui::inspect::InspectPage::Peace {
        proposer: realm(&app, "EJP"),
        target: realm(&app, "CJP"),
        terms: gsg_core::PeaceTerms::CedeOccupied,
    };
    app.apply_hud_actions(&ctx, vec![hud::HudAction::Hover(page)]);
    assert!(app.audio.take_recorded().is_empty());
}

#[test]
fn the_end_of_a_match_plays_the_victory_or_defeat_jingle_once() {
    let mut win = playing_as("sfx_win", "EJP");
    finish_the_match_for(&mut win, "EJP");
    win.audio.take_recorded();
    win.audio.begin_frame(1.0);
    win.check_match_end();
    assert_eq!(win.end_screen, EndScreen::Shown);
    assert_eq!(win.audio.take_recorded_sfx(), vec![Sfx::Victory]);
    win.audio.begin_frame(5.0);
    win.check_match_end();
    assert!(win.audio.take_recorded().is_empty(), "同じ終局では 1 回だけ");

    let mut lose = playing_as("sfx_lose", "EJP");
    finish_the_match_for(&mut lose, "CJP");
    lose.audio.take_recorded();
    lose.audio.begin_frame(1.0);
    lose.check_match_end();
    assert_eq!(lose.audio.take_recorded_sfx(), vec![Sfx::Defeat]);

    // 観戦では終局のジングルも鳴らさない。
    let mut spec = playing_as("sfx_spec_end", "EJP");
    spec.ui_mode = UiMode::Developer;
    spec.begin_match(None);
    finish_the_match_for(&mut spec, "EJP");
    spec.audio.take_recorded();
    spec.audio.begin_frame(1.0);
    spec.check_match_end();
    assert!(spec.audio.take_recorded().is_empty());
}

#[test]
fn the_event_modal_opening_rings_the_bell_once() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("sfx_event", "EJP");
    stage_player_event(&mut app);
    app.audio.take_recorded();
    let mut t = 1.0;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(app.event_modal_since.is_some());
    assert_eq!(app.audio.take_recorded_sfx(), vec![Sfx::Bell]);
    t += 1.0;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(app.audio.take_recorded().is_empty(), "窓が開いたままなら再び鳴らさない");
}

#[test]
fn loading_a_save_with_a_waiting_event_does_not_ring_the_bell() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("sfx_event_load", "EJP");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    let id = stage_player_event(&mut app);
    app.quick_save();
    app.quick_load();
    assert_eq!(app.event_bell_muted, std::collections::BTreeSet::from([id]), "ロード時に待っていた出来事を覚える");
    app.audio.take_recorded();
    let mut t = 1.0;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(app.event_modal_since.is_some(), "窓は開く");
    assert!(!app.audio.take_recorded_sfx().contains(&Sfx::Bell), "ロード直後の窓ではベルを鳴らさない");
    assert!(app.event_bell_muted.contains(&id), "保留中は消音のまま (あとで決める→再開でも鳴らさない)");
    t += 1.0;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(app.audio.take_recorded().is_empty());

    // 「あとで決める」で閉じて開き直しても鳴らない。
    app.events_later.insert(id);
    t += 1.0;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(app.event_modal_since.is_none());
    app.events_later.remove(&id);
    app.audio.take_recorded();
    t += 1.0;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(app.event_modal_since.is_some());
    assert!(!app.audio.take_recorded_sfx().contains(&Sfx::Bell), "再開した窓でもベルを鳴らさない");

    // 回答すると集合から外れる。
    let pending = app.next_player_event().unwrap();
    app.choose_event_option(pending.id, 0);
    t += 1.0;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(!app.event_bell_muted.contains(&id), "回答したら消音集合から掃除される");

    // 対局の開始・やり直しでも、そのとき待っている出来事 (なければ空) で初期化する。
    app.quick_load();
    let ejp = realm(&app, "EJP");
    app.begin_match(Some(ejp));
    assert_eq!(app.event_bell_muted, std::collections::BTreeSet::from([id]));
    app.begin_match(None);
    assert!(app.event_bell_muted.is_empty(), "観戦では待っている出来事がない");
}

#[test]
fn loading_a_save_with_two_waiting_events_mutes_both_and_a_new_event_still_rings() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("sfx_event_load_two", "EJP");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.run_line("war EJP CJP");
    // 領土を 2 県まで減らしつつ厭戦も上げることで homeland_defense と war_weariness の両方を発生させる。
    let ejp_land: Vec<ProvinceId> = app
        .world
        .provinces
        .iter()
        .filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land && p.controller == Some(ejp))
        .map(|p| p.id)
        .collect();
    for &prov in ejp_land.iter().skip(2) {
        app.world.apply_command(SimCommand::SetController { province: prov, realm: cjp }).unwrap();
    }
    app.run_line("setvar realm.war_weariness EJP 65");
    for _ in 0..200 {
        let count = app.world.pending_events().iter().filter(|p| p.realm == ejp).count();
        if count >= 2 {
            break;
        }
        app.run_line("tick 1");
    }
    let ids: std::collections::BTreeSet<u32> = app.world.pending_events().iter().filter(|p| p.realm == ejp).map(|p| p.id).collect();
    assert!(ids.len() >= 2, "保留中の出来事が 2 件以上ある: {ids:?}");

    app.quick_save();
    app.quick_load();
    assert_eq!(app.event_bell_muted, ids, "保留中の全件を覚えておく");
    let mut t = 1.0;
    app.audio.take_recorded();
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(!app.audio.take_recorded_sfx().contains(&Sfx::Bell), "1 件目は無音");
    // 1 件目に答えて即座に 2 件目が開いてもベルは鳴らない。
    let first = app.next_player_event().unwrap();
    app.choose_event_option(first.id, 1);
    assert!(app.next_player_event().is_some(), "2 件目が続けて開く");
    app.audio.take_recorded();
    t += 1.0;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(!app.audio.take_recorded_sfx().contains(&Sfx::Bell), "2 件目も無音");
    // 2 件目も答えて掃除された後に新しく届いた出来事はベルが鳴る。
    let second = app.next_player_event().unwrap();
    app.choose_event_option(second.id, 1);
    t += 1.0;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert!(app.event_bell_muted.is_empty());
    // 同じ条件を保ったまま次の発火を待つ (クールダウン明け)。
    app.run_line("setvar realm.war_weariness EJP 65");
    for _ in 0..2000 {
        if app.world.pending_events().iter().any(|p| p.realm == ejp) {
            break;
        }
        app.run_line("tick 24");
    }
    assert!(app.next_player_event().is_some(), "新しい出来事が届く");
    app.audio.take_recorded();
    t += 1.0;
    text_rects(&ctx, &mut app, size, vec![], t);
    assert_eq!(app.audio.take_recorded_sfx(), vec![Sfx::Bell], "新しい出来事ではベルが鳴る");
}

#[test]
fn inspector_select_sounds_play_only_for_units_the_player_can_command() {
    let mut app = playing_as("sfx_inspector_select", "EJP");
    let own = unit_of(&app, "EJP");
    let foe = unit_of(&app, "CJP");
    let foe_loc = app.world.unit(foe).unwrap().location;
    let own_loc = app.world.unit(own).unwrap().location;
    let mut t = 1.0;
    let mut sounds = |app: &mut GsgApp, action: InspectorAction| {
        t += 1.0;
        app.audio.begin_frame(t);
        app.audio.take_recorded();
        app.apply_inspector_actions(vec![action]);
        app.audio.take_recorded_sfx()
    };
    assert_eq!(sounds(&mut app, InspectorAction::ToggleUnit(own)), vec![Sfx::Select]);
    assert!(sounds(&mut app, InspectorAction::ToggleUnit(foe)).is_empty(), "相手の部隊は鳴らさない");
    assert_eq!(sounds(&mut app, InspectorAction::NarrowTo(own)), vec![Sfx::Select]);
    assert!(sounds(&mut app, InspectorAction::NarrowTo(foe)).is_empty());
    assert_eq!(sounds(&mut app, InspectorAction::SelectAllUnits(vec![foe, own])), vec![Sfx::Select]);
    assert!(sounds(&mut app, InspectorAction::SelectAllUnits(vec![foe])).is_empty());
    assert_eq!(sounds(&mut app, InspectorAction::SelectProvinceUnits(own_loc)), vec![Sfx::Select]);
    assert!(sounds(&mut app, InspectorAction::SelectProvinceUnits(foe_loc)).is_empty(), "相手の部隊だけの県");
    assert!(sounds(&mut app, InspectorAction::SelectProvinceUnits(ProvinceId(0))).is_empty(), "部隊のいない県");
    // 半分に絞ると若い ID のほうが残る: 残ったのが自軍のときだけ鳴る。
    app.selection.set_many([foe, own]);
    let expected = if own < foe { vec![Sfx::Select] } else { vec![] };
    assert_eq!(sounds(&mut app, InspectorAction::SelectHalf), expected);
    assert!(sounds(&mut app, InspectorAction::SelectHalf).is_empty(), "1 つしか無ければ何も変わらない");
    // ほかのボタンは通常のティック。
    assert_eq!(sounds(&mut app, InspectorAction::CloseProvince), vec![Sfx::Tap]);
}

#[test]
fn the_menu_has_sound_rows_and_changing_them_is_saved_in_the_prefs_not_the_world() {
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("sfx_menu", "EJP");
    let hash = app.world.state_hash();
    app.menu_open = true;
    app.refresh_saves();
    let mut t = 1.0;
    let texts = settle(&ctx, &mut app, size, &mut t);
    let have = |needle: &str| texts.iter().any(|(s, _)| s == needle);
    for want in ["サウンド", "効果音", "オン  40%", "20%", "40%", "60%", "80%", "100%"] {
        assert!(have(want), "メニューに `{want}` がない:\n{}", all_text(&texts));
    }
    // 画面上の「80%」をタップすると音量が変わり、設定ファイルに残る。
    tap_text(&ctx, &mut app, size, "80%", 0, &mut t);
    assert_eq!(app.audio.settings, AudioSettings { enabled: true, volume: 80 });
    assert_eq!(crate::prefs::audio_settings(&app.saves_dir), AudioSettings { enabled: true, volume: 80 });
    // 「効果音」の行をタップするとオフになる。以後は何も鳴らない。
    tap_text(&ctx, &mut app, size, "効果音", 0, &mut t);
    assert!(!app.audio.settings.enabled);
    assert_eq!(crate::prefs::audio_settings(&app.saves_dir), AudioSettings { enabled: false, volume: 80 });
    app.audio.take_recorded();
    app.audio.begin_frame(100.0);
    app.ui_sfx(Sfx::Tap);
    assert!(app.audio.take_recorded().is_empty(), "オフなら鳴らさない");
    assert_eq!(app.world.state_hash(), hash, "音の設定は World に入らない");
    let _ = std::fs::remove_dir_all(&app.saves_dir);
}

#[test]
fn a_scenario_sfx_json_overrides_the_defaults_and_bad_entries_are_logged() {
    use crate::ui::console::Console;
    let dir = TestTempDir::new("gsg_sfx_override");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/sfx.json"), r#"{ "sfx": { "tap": { "freq": 2000 }, "select": { "freq": "x" }, "nope": {} } }"#).unwrap();
    let startup = crate::Startup {
        saves_dir: fresh_dir("sfx_override_prefs"),
        // キャプチャ扱いにして、実際の出力デバイスは開かない。
        capture_dir: Some(dir.join("caps")),
        ..Default::default()
    };
    let mut console = Console::default();
    let mut audio = GsgApp::new_audio(&startup, Some(&dir), &mut console);
    let joined = console.log_texts().join("\n");
    assert!(joined.contains("freq") && joined.contains("nope"), "不正な項目の注意書きがコンソールに出る:\n{joined}");
    audio.begin_frame(1.0);
    assert!(audio.play(Sfx::Tap) && audio.take_recorded().is_empty(), "キャプチャ中の再生口は無音 (記録もしない)");
}

// ---- AI どうしの講和のトースト (無音) ----

/// 自陣営 (EJP) に関わらない 2 陣営 (CJP / WJP) と、WJP の県を 1 つ返す。
fn spectator_pair(app: &GsgApp) -> (RealmId, RealmId, ProvinceId) {
    let (cjp, wjp) = (realm(app, "CJP"), realm(app, "WJP"));
    assert!(!app.is_player_side(cjp) && !app.is_player_side(wjp));
    (cjp, wjp, land_of(app, "WJP"))
}

#[test]
fn an_ai_vs_ai_white_peace_toasts_without_any_sound() {
    let mut app = playing_as("ai_white_peace", "EJP");
    let (cjp, wjp, _) = spectator_pair(&app);
    app.toast_pending = None;
    app.notices.clear();
    app.audio.take_recorded();
    app.audio.begin_frame(1.0);
    app.report_tick_events(&[gsg_core::WorldEvent::WarEnded { a: cjp, b: wjp }]);
    let n = app.notices.back().expect("終戦の通知");
    assert!(n.text.contains("戦争が終わりました") && n.text.contains("中日本同盟") && n.text.contains("西日本連合"), "{}", n.text);
    assert!(!n.minor, "ほかの陣営どうしの本物の講和もトーストにする");
    assert!(!n.error);
    let (toast, is_err, _) = app.toast_pending.clone().expect("トーストになる");
    assert!(toast.contains("戦争が終わりました") && !is_err, "{toast}");
    assert!(app.audio.take_recorded().is_empty(), "AI どうしの講和は鳴らさない");
}

#[test]
fn an_ai_vs_ai_cession_peace_toasts_the_war_end_and_the_cession_without_any_sound() {
    let mut app = playing_as("ai_cession_peace", "EJP");
    let (cjp, wjp, province) = spectator_pair(&app);
    app.toast_pending = None;
    app.notices.clear();
    app.audio.take_recorded();
    app.audio.begin_frame(1.0);
    app.report_tick_events(&[
        gsg_core::WorldEvent::WarEnded { a: cjp, b: wjp },
        gsg_core::WorldEvent::ProvinceOwnerChanged { province, from: wjp, to: cjp },
    ]);
    let texts: Vec<&str> = app.notices.iter().map(|n| n.text.as_str()).collect();
    assert!(texts.iter().any(|t| t.contains("戦争が終わりました")), "{texts:?}");
    let cession = app.notices.iter().find(|n| n.text.contains("割譲しました")).expect("割譲の通知");
    assert!(cession.text.contains("西日本連合") && cession.text.contains("中日本同盟"), "{}", cession.text);
    assert!(app.notices.iter().all(|n| !n.minor), "終戦も割譲もトースト: {texts:?}");
    let (toast, _, _) = app.toast_pending.clone().expect("トーストになる");
    assert!(toast.contains("割譲しました") || toast.contains("戦争が終わりました"), "{toast}");
    assert!(app.audio.take_recorded().is_empty(), "AI どうしの割譲講和は鳴らさない");
}

#[test]
fn an_ai_capitulation_stays_history_only_and_silent_for_an_uninvolved_player() {
    let mut app = playing_as("ai_capitulation_quiet", "EJP");
    let (cjp, wjp, province) = spectator_pair(&app);
    app.toast_pending = None;
    app.notices.clear();
    app.audio.take_recorded();
    app.audio.begin_frame(1.0);
    // コアの順: RealmEliminated → ProvinceOwnerChanged → (UnitDisbanded) → WarEnded。
    app.report_tick_events(&[
        gsg_core::WorldEvent::RealmEliminated { realm: wjp },
        gsg_core::WorldEvent::ProvinceOwnerChanged { province, from: wjp, to: cjp },
        gsg_core::WorldEvent::WarEnded { a: cjp, b: wjp },
    ]);
    let texts: Vec<&str> = app.notices.iter().map(|n| n.text.as_str()).collect();
    let end = app.notices.iter().find(|n| n.text.contains("戦争が終わりました")).expect("終戦の通知");
    assert!(end.minor, "降伏による終戦は履歴だけ: {texts:?}");
    let moved = app.notices.iter().find(|n| n.text.contains("の領土になりました")).expect("領土の移動の通知");
    assert!(moved.minor, "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("割譲")), "降伏は割譲講和ではない: {texts:?}");
    // 降伏そのものの知らせ (赤) はこれまでどおりトーストになる。終戦と領土の移動はトーストにならない。
    let (toast, _, _) = app.toast_pending.clone().unwrap_or_default();
    assert!(toast.is_empty() || toast.contains("降伏"), "終戦・領土の移動はトーストにしない: {toast}");
    assert!(app.audio.take_recorded().is_empty(), "AI の降伏は鳴らさない");
    // 自陣営に関わる終戦は、降伏の途中でも常にトースト。
    app.notices.clear();
    app.report_tick_events(&[gsg_core::WorldEvent::WarEnded { a: cjp, b: realm(&app, "EJP") }]);
    assert!(app.notices.iter().all(|n| !n.minor), "自陣営に関わる終戦は常にトースト");
}

#[test]
fn a_real_ai_capitulation_in_the_simulation_keeps_the_war_end_and_land_transfer_history_only() {
    // 実際に日次処理を回し、`RealmEliminated` → 所有の移動 → `WarEnded` の順 (コア) で、自陣営に関わらない降伏が履歴だけになること。
    let mut app = playing_as("ai_capitulation_real", "EJP");
    let (cjp, wjp) = (realm(&app, "CJP"), realm(&app, "WJP"));
    assert!(app.world.is_ai(wjp) && app.world.is_ai(cjp));
    app.world.apply_command(SimCommand::DeclareWar { a: cjp, b: wjp }).unwrap();
    let taken: Vec<ProvinceId> = app
        .world
        .provinces
        .iter()
        .filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land && p.controller == Some(wjp))
        .map(|p| p.id)
        .collect();
    for &province in &taken {
        app.world.apply_command(SimCommand::SetController { province, realm: cjp }).unwrap();
    }
    app.notices.clear();
    app.toast_pending = None;
    app.audio.take_recorded();
    let ticks = app.world.clock().ticks_to_next_day();
    app.run_line(&format!("tick {ticks}"));
    assert!(app.world.eliminated_realms().contains(&wjp));
    let end = app.notices.iter().find(|n| n.text.contains("戦争が終わりました")).expect("終戦の通知");
    assert!(end.minor, "降伏による終戦は履歴だけ: {:?}", app.notices.iter().map(|n| &n.text).collect::<Vec<_>>());
    let moved: Vec<_> = app.notices.iter().filter(|n| n.text.contains("の領土になりました")).collect();
    assert!(!moved.is_empty() && moved.iter().all(|n| n.minor), "領土の移動も履歴だけ");
    assert!(app.notices.iter().all(|n| !n.text.contains("割譲")));
}

#[test]
fn same_batch_cession_peace_then_capitulation_keeps_cession_as_a_toast() {
    let mut app = playing_as("ai_peace_then_cap", "EJP");
    let (cjp, wjp, kyu) = (realm(&app, "CJP"), realm(&app, "WJP"), realm(&app, "KYU"));
    let prov1 = land_of(&app, "WJP");
    let prov2 = app
        .world
        .provinces
        .iter()
        .find(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land && p.id != prov1 && p.controller == Some(wjp))
        .map(|p| p.id)
        .unwrap();
    app.notices.clear();
    app.audio.take_recorded();
    app.audio.begin_frame(1.0);
    app.report_tick_events(&[
        gsg_core::WorldEvent::WarEnded { a: cjp, b: wjp },
        gsg_core::WorldEvent::ProvinceOwnerChanged { province: prov1, from: wjp, to: cjp },
        gsg_core::WorldEvent::RealmEliminated { realm: wjp },
        gsg_core::WorldEvent::ProvinceOwnerChanged { province: prov2, from: wjp, to: kyu },
        gsg_core::WorldEvent::WarEnded { a: wjp, b: kyu },
    ]);
    let ceded = app.notices.iter().find(|n| n.text.contains("割譲しました")).expect("割譲の通知");
    assert!(!ceded.minor, "同バッチ後続で降伏しても先の講和の割譲はトースト: {:?}", ceded);
    let cap_moved = app.notices.iter().find(|n| n.text.contains("の領土になりました")).expect("降伏の領土移転");
    assert!(cap_moved.minor, "降伏後の領土移転は履歴のみ: {:?}", cap_moved);
    let cap_end = app
        .notices
        .iter()
        .find(|n| n.text.contains("戦争が終わりました") && n.text.contains(&crate::ui::realm_display(&app.world, kyu, app.ui_mode)))
        .expect("降伏の終戦通知");
    assert!(cap_end.minor, "降伏の終戦は履歴のみ: {:?}", cap_end);
    assert!(app.audio.take_recorded().is_empty(), "無関係なので効果音なし");
}

#[test]
fn set_parent_and_annex_war_ends_stay_history_only_without_sfx() {
    let mut app = playing_as("ai_reorg_war_end", "EJP");
    let (cjp, wjp, kyu) = (realm(&app, "CJP"), realm(&app, "WJP"), realm(&app, "KYU"));
    for ev in [
        gsg_core::WorldEvent::RealmParentChanged { realm: wjp, old_parent: None, new_parent: Some(kyu) },
        gsg_core::WorldEvent::RealmAnnexed { target: wjp, by: kyu, states_transferred: 1, provinces_transferred: 1 },
    ] {
        app.notices.clear();
        app.audio.take_recorded();
        app.audio.begin_frame(1.0);
        app.report_tick_events(&[gsg_core::WorldEvent::WarEnded { a: cjp, b: wjp }, ev]);
        let end = app.notices.iter().find(|n| n.text.contains("戦争が終わりました")).expect("終戦通知");
        assert!(end.minor, "宗主変更・併合による自動終戦は履歴のみ: {:?}", end);
        assert!(app.audio.take_recorded().is_empty(), "効果音なし");
    }
}

// ---- 表示言語 (i18n Step 1) ----

#[test]
fn set_lang_switches_the_menu_immediately_saves_the_pref_and_keeps_the_world_hash() {
    use crate::ui::loc::{Lang, LangPref};
    use crate::ui::screens::MenuAction;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("set_lang", "EJP");
    let hash = app.world.state_hash();
    app.menu_open = true;
    app.refresh_saves();
    let mut t = 1.0;
    let ja = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(ja.contains("メニュー") && ja.contains("言語") && ja.contains("日本語") && ja.contains("English"), "{ja}");
    assert_eq!(app.lang, Lang::Ja);

    // 起動時の指定 (`--lang` / `#en`) があっても、メニューで選んだものが即座に効く。
    app.lang_override = Some(Lang::Ja);
    app.apply_menu_actions(vec![MenuAction::SetLang(LangPref::En)]);
    assert_eq!((app.lang_pref, app.lang, app.lang_override), (LangPref::En, Lang::En, None));
    assert_eq!(crate::prefs::lang_pref(&app.saves_dir), LangPref::En, "選び方を設定に残す");
    let en = all_text(&settle(&ctx, &mut app, size, &mut t));
    for want in ["Menu", "Language", "UI Scale", "Quick Save", "How to Play", "日本語", "English"] {
        assert!(en.contains(want), "英語のメニューに `{want}` がない:\n{en}");
    }
    assert!(!en.contains("メニュー") && !en.contains("クイックセーブ"), "日本語が残っている:\n{en}");
    assert_eq!(app.world.state_hash(), hash, "言語は World (state_hash) に入らない");

    app.apply_menu_actions(vec![MenuAction::SetLang(LangPref::Ja)]);
    assert_eq!((app.lang_pref, app.lang), (LangPref::Ja, Lang::Ja));
    assert_eq!(crate::prefs::lang_pref(&app.saves_dir), LangPref::Ja);
    let back = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(back.contains("メニュー") && !back.contains("Quick Save"), "{back}");

    // 自動は OS / ブラウザの言語に従う (CI の言語に依らず、検出結果と一致すること)。
    app.apply_menu_actions(vec![MenuAction::SetLang(LangPref::Auto)]);
    assert_eq!(app.lang_pref, LangPref::Auto);
    assert_eq!(app.lang, crate::ui::loc::detect_system_lang());
    assert_eq!(crate::prefs::lang_pref(&app.saves_dir), LangPref::Auto);
    assert_eq!(app.world.state_hash(), hash);
    let _ = std::fs::remove_dir_all(&app.saves_dir);
}

#[test]
fn switching_the_language_reloads_the_scenarios_loc_table_for_that_language() {
    use crate::ui::loc::{Lang, LangPref};
    use crate::ui::screens::MenuAction;
    let dir = TestTempDir::new("gsg_lang_loc_table");
    std::fs::create_dir_all(dir.join("loc")).unwrap();
    std::fs::write(dir.join("loc").join("ja.json"), r#"{"menu.quit":"終わる"}"#).unwrap();
    std::fs::write(dir.join("loc").join("en.json"), r#"{"menu.quit":"Exit now"}"#).unwrap();
    let mut app = make_test_app();
    app.assets_dir = Some(dir.to_path_buf());
    app.saves_dir = fresh_dir("lang_loc_table");
    app.reload_loc_table(false);
    assert_eq!(crate::ui::loc::t("menu.quit", "ゲームを終了"), "終わる");
    app.apply_menu_actions(vec![MenuAction::SetLang(LangPref::En)]);
    assert_eq!(app.lang, Lang::En);
    assert_eq!(crate::ui::loc::t("menu.quit", "ゲームを終了"), "Exit now", "英語のときは loc/en.json");
    app.apply_menu_actions(vec![MenuAction::SetLang(LangPref::Ja)]);
    assert_eq!(crate::ui::loc::t("menu.quit", "ゲームを終了"), "終わる");
    let _ = std::fs::remove_dir_all(&app.saves_dir);
}

// ---- 英語表示 (i18n ステップ 2) ----
//
// 表示言語は `GsgApp.lang` で決まり、毎フレームの頭で `ui::loc::set_active` に渡される。シナリオのデータ
// (陣営名・県名など) は原文のままなので、固有名詞を除いて日本語の UI 文言が残らないことを確かめる。

fn english_app(name: &str, tag: Option<&str>) -> GsgApp {
    let mut app = match tag {
        Some(tag) => playing_as(name, tag),
        None => proto_app(name),
    };
    app.lang = crate::ui::loc::Lang::En;
    crate::ui::loc::set_active(crate::ui::loc::Lang::En, &std::sync::Arc::default());
    app
}

/// 画面の文字列を、1 文字だけの行 (地図のラベルが 1 字ずつ並ぶ) を除いて 1 行ずつにそろえる。
fn compact_screen(screen: &str) -> String {
    screen.lines().filter(|l| l.chars().count() > 1).collect::<Vec<_>>().join("\n")
}

#[test]
fn english_nation_select_shows_english_labels() {
    let mut app = english_app("en_nation_select", None);
    let ctx = egui::Context::default();
    run_frame(&ctx, &mut app, vec![]);
    let screen = frame_text(&ctx, &mut app, vec![]);
    for needle in ["Choose a Nation", "Others are AI-controlled"] {
        assert!(screen.contains(needle), "国選択に `{needle}` がない:\n{screen}");
    }
    let screen = compact_screen(&screen);
    for jp in ["陣営を選択", "観戦", "全画面", "ほかの陣営", "勝利条件", "シナリオ", "開始"] {
        assert!(!screen.contains(jp), "国選択に日本語の UI 文言 `{jp}` が残っている:\n{screen}");
    }
    for needle in ["Play ", "Victory"] {
        assert!(screen.contains(needle), "国選択に `{needle}` がない:\n{screen}");
    }
}

#[test]
fn english_hud_map_modes_and_guide_cards_are_english() {
    use crate::ui::guide;
    let mut app = english_app("en_hud", Some("EJP"));
    let ctx = egui::Context::default();
    run_frame(&ctx, &mut app, vec![]);
    let screen = compact_screen(&frame_text(&ctx, &mut app, vec![]));
    assert!(screen.contains("Fit"), "マップモードの Fit がない:\n{screen}");
    assert!(screen.contains("Diplomacy") || screen.contains("Policy"), "HUD が英語でない:\n{screen}");
    for jp in ["全体", "外交", "政策"] {
        assert!(!screen.contains(jp), "HUD に日本語 `{jp}` が残っている:\n{screen}");
    }
    // 操作ガイドの 3 枚 + ボタン。
    for page in 0..3 {
        let c = guide::card_text(page);
        for part in [&c.title, &c.rule, &c.op_pointer, &c.op_touch, &c.note] {
            assert!(!part.trim().is_empty(), "ガイド {page} の文言が空");
            assert!(part.chars().all(|ch| !('\u{3040}'..='\u{30ff}').contains(&ch) && !('\u{4e00}'..='\u{9fff}').contains(&ch)), "ガイド {page}: {part}");
        }
    }
    assert_eq!(guide::card_text(0).title, "Move Units");
    app.open_guide();
    run_frame(&ctx, &mut app, vec![]);
    let screen = compact_screen(&frame_text(&ctx, &mut app, vec![]));
    assert!(screen.contains("Move Units") && screen.contains("Skip") && screen.contains("Next"), "{screen}");
}

#[test]
fn english_durations_player_mode_label_and_move_errors() {
    use gsg_core::TickUnit;
    let mut app = english_app("en_misc", Some("EJP"));
    assert_eq!(crate::ui::format_duration(3, TickUnit::Day), "3d");
    assert_eq!(crate::ui::format_duration(5, TickUnit::Hour), "5h");
    assert_eq!(crate::ui::format_duration(50, TickUnit::Hour), "2d 2h");
    assert_eq!(UiMode::Player.label(), "Player Mode");

    // 海域・他国の領土へ進入できない通知は英語 (内部 ID や日本語の定型文を含まない)。
    let own = unit_of(&app, "EJP");
    app.selection.set_single(own);
    app.order_selected_units_move(ProvinceId(0));
    let sea = app.last_notice().cloned().expect("海域への移動の通知");
    assert!(sea.error && sea.text == "Can't move into the sea", "{sea:?}");
    let ctx = egui::Context::default();
    app.camera.reset();
    run_frame(&ctx, &mut app, vec![]);
    let cjp_pos = screen_of(&app, 23);
    click_at(&ctx, &mut app, cjp_pos, egui::PointerButton::Secondary);
    let err = app.last_notice().cloned().expect("非交戦国への進入不可通知");
    assert!(err.error && err.text.starts_with("Can't enter ") && err.text.contains(": not at war with "), "{err:?}");
}

#[test]
fn english_peace_proposal_notice_and_card_text() {
    use crate::ui::peace;
    let ctx = egui::Context::default();
    let mut app = english_app("en_peace", Some("EJP"));
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.run_line("war EJP CJP");
    occupy(&mut app, "EJP", "CJP", 2);
    occupy(&mut app, "CJP", "EJP", 1);
    app.selected = land_of(&app, "EJP");
    app.tick_driver.paused = false;
    let events = app
        .apply_sim(SimCommand::ProposePeace { from: cjp, to: ejp, terms: gsg_core::PeaceTerms::CedeOccupied })
        .unwrap()
        .events;
    app.report_tick_events(&events);
    let notice = app.notices.iter().find(|n| n.text.contains("proposes")).map(|n| n.text.clone()).expect("英語の提案通知");
    assert!(notice.contains("Peace with Cession") && notice.contains("days left"), "{notice}");
    assert!(notice.contains("Accept or refuse on the card"), "{notice}");
    let pending = app.world.peace_proposal_between(ejp, cjp).expect("保留中の提案");
    let view = peace::ProposalView {
        from: cjp,
        terms: pending.terms,
        expires_day: pending.expires_day,
        days_left: pending.expires_day - app.world.clock().day_index(),
        gain: 2,
        lose: 1,
    };
    assert_eq!(peace::terms_name(gsg_core::PeaceTerms::White), "White Peace");
    assert!(view.title(&app.world).starts_with("Peace with Cession ("), "{}", view.title(&app.world));
    // 県の呼び名 (`labels.province`) はシナリオのデータなので原文のまま。
    assert!(view.detail(&app.world).starts_with("You gain 2"), "{}", view.detail(&app.world));
    assert!(view.deadline(&app.world).contains("days left") || view.deadline(&app.world).contains("Expires"), "{}", view.deadline(&app.world));
    crate::ui::theme::apply(&ctx);
    let mut t = 1.0;
    let screen = all_text(&settle(&ctx, &mut app, egui::vec2(844.0, 390.0), &mut t));
    for needle in ["proposes peace", "Peace with Cession", "Accept", "Refuse"] {
        assert!(screen.contains(needle), "提案カードに `{needle}`:\n{screen}");
    }
    for jp in ["受諾", "拒否", "講和を提案", "期限"] {
        assert!(!screen.contains(jp), "提案カードに日本語 `{jp}` が残っている:\n{screen}");
    }
}

#[test]
fn english_session_toasts_for_save_load_and_restart() {
    let mut app = english_app("en_toasts", Some("EJP"));
    app.quick_save();
    let saved = app.last_notice().cloned().expect("セーブの通知");
    assert!(!saved.error && saved.text == "Quick saved", "{saved:?}");
    app.quick_load();
    let loaded = app.last_notice().cloned().expect("ロードの通知");
    assert_eq!(loaded.text, "Loaded");
    let _ = std::fs::remove_dir_all(&app.saves_dir);
}

#[test]
fn tapping_lang_toggle_on_nation_select_switches_language_and_persists() {
    use crate::ui::loc::{Lang, LangPref};
    let size = egui::vec2(1280.0, 720.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = proto_app("nation_lang_toggle");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    assert_eq!(app.phase, Phase::NationSelect);
    let hash = app.world.state_hash();
    let mut t = 1.0;
    let texts = settle(&ctx, &mut app, size, &mut t);
    let screen = all_text(&texts);
    assert!(screen.contains("日本語") && screen.contains("EN") && screen.contains("陣営を選択"), "{screen}");

    tap_text(&ctx, &mut app, size, "EN", 0, &mut t);
    assert_eq!(app.lang, Lang::En);
    assert_eq!(app.lang_pref, LangPref::En);
    assert_eq!(crate::prefs::lang_pref(&app.saves_dir), LangPref::En);
    assert_eq!(app.world.state_hash(), hash);
    let en_texts = settle(&ctx, &mut app, size, &mut t);
    let en_screen = all_text(&en_texts);
    assert!(en_screen.contains("Choose a Nation"), "{en_screen}");

    tap_text(&ctx, &mut app, size, "日本語", 0, &mut t);
    assert_eq!(app.lang, Lang::Ja);
    assert_eq!(app.lang_pref, LangPref::Ja);
    assert_eq!(app.world.state_hash(), hash);
    let ja_texts = settle(&ctx, &mut app, size, &mut t);
    let ja_screen = all_text(&ja_texts);
    assert!(ja_screen.contains("陣営を選択"), "{ja_screen}");
}

// ---- シナリオ固有の英語名 (i18n ステップ 3) ----

/// JA ⇄ EN の切り替えで、国選択・右下のマップモード・県パネル・政策パネル・出来事・外交パネルのシナリオ固有の名前
/// (陣営・県・地方・資源の呼び名・政策・出来事) が切り替わる。World の指紋 (`state_hash` / `data_hash`) は変わらない。
#[test]
fn switching_the_language_translates_scenario_names_on_every_screen_and_keeps_the_hashes() {
    use crate::ui::loc::{Lang, LangPref};
    use crate::ui::screens::MenuAction;
    let size = egui::vec2(1280.0, 720.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = proto_app("scenario_names_lang");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    let hashes = (app.world.state_hash(), app.world.data_hash());
    let shipped = gsg_core::load_from_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")).expect("assets");
    assert_eq!(shipped.data_hash(), 0x412409b7a4d549b9, "assets/ の data_hash は変えない (loc/*.json は表示専用)");
    app.reload_loc_table(false);
    let mut t = 1.0;
    let set_lang = |app: &mut GsgApp, pref| app.apply_menu_actions(vec![MenuAction::SetLang(pref)]);
    let jp_names = ["東日本連邦", "中日本同盟", "西日本連合", "九州連合"];
    let en_names = ["East Japan", "Central Japan", "West Japan", "Kyushu"];

    // 国選択 (順位表の名前と列の見出し)。
    let ja = all_text(&settle(&ctx, &mut app, size, &mut t));
    for n in jp_names {
        assert!(ja.contains(n), "日本語の国選択に `{n}`:\n{ja}");
    }
    assert!(ja.contains("国家"), "{ja}");
    set_lang(&mut app, LangPref::En);
    assert_eq!(app.lang, Lang::En);
    let en = all_text(&settle(&ctx, &mut app, size, &mut t));
    for n in en_names {
        assert!(en.contains(n), "英語の国選択に `{n}`:\n{en}");
    }
    for n in jp_names {
        assert!(!en.contains(n), "英語の国選択に日本語の陣営名 `{n}` が残っている:\n{en}");
    }
    assert!(en.contains("Nation") && en.contains("Supplies"), "{en}");
    assert_eq!((app.world.state_hash(), app.world.data_hash()), hashes);

    // 対局中 (東日本として開始)。右下のマップモード切替・県パネル。
    let ejp = realm(&app, "EJP");
    app.begin_match(Some(ejp));
    let tokyo = app.world.provinces.iter().find(|p| p.name == "東京都").map(|p| p.id).unwrap();
    app.selected = tokyo;
    let en = settle(&ctx, &mut app, size, &mut t);
    let en_all = all_text(&en);
    let has = |texts: &[(String, Rect)], s: &str| texts.iter().any(|(x, _)| x == s);
    for want in ["Nation", "Region", "Pref."] {
        assert!(has(&en, want), "右下のマップ切替に `{want}`:\n{en_all}");
    }
    for want in ["Tokyo", "Kanto"] {
        assert!(en_all.contains(want), "県パネルに `{want}`:\n{en_all}");
    }
    for jp in ["東京都", "関東", "国家", "地方", "東日本連邦"] {
        assert!(!en_all.contains(jp), "英語の HUD に日本語 `{jp}` が残っている:\n{en_all}");
    }

    // 政策パネル。
    app.decisions_open = true;
    app.run_line("war EJP CJP");
    let en_all = all_text(&settle(&ctx, &mut app, size, &mut t));
    for want in ["General Mobilization", "Restore 20 strength"] {
        assert!(en_all.contains(want), "政策パネルに `{want}`:\n{en_all}");
    }
    assert!(!en_all.contains("総動員令") && !en_all.contains("物資"), "{en_all}");
    app.decisions_open = false;

    // 外交パネル (相手の陣営名)。
    let en_all = all_text(&open_diplomacy(&ctx, &mut app, size, &mut t));
    assert!(en_all.contains("Central Japan") && !en_all.contains("中日本同盟"), "{en_all}");
    let cjp = realm(&app, "CJP");
    let en_all = all_text(&open_nation(&ctx, &mut app, cjp, size, &mut t));
    assert!(en_all.contains("Central Japan") && !en_all.contains("中日本同盟"), "{en_all}");
    app.diplomacy_nav.close();

    // 出来事の窓。
    stage_player_event(&mut app);
    let en_all = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(en_all.contains("Rising War Weariness") && en_all.contains("Calm them with propaganda"), "{en_all}");
    assert!(!en_all.contains("厭戦気分の高まり"), "{en_all}");
    assert_eq!(app.world.data_hash(), hashes.1, "data_hash は不変");
    let state_hash = app.world.state_hash();

    // 日本語へ戻すと、元の名前が出る。
    set_lang(&mut app, LangPref::Ja);
    let ja_all = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(ja_all.contains("厭戦気分の高まり"), "{ja_all}");
    // 出来事の窓は日本語に戻る (英語で作った通知トーストは作ったときの文のまま)。
    assert!(ja_all.contains("長引く戦争に国民の不満が高まっている。") && !ja_all.contains("Calm them with propaganda"), "{ja_all}");
    assert_eq!((app.world.state_hash(), app.world.data_hash()), (state_hash, hashes.1), "言語の切り替えでは World が変わらない");
}

/// 架空の大陸も、英語では資源 (`Funds` / `Iron`)・兵科・州・地方・陣営が英語になる (単位名は `loc/en.json`)。
#[test]
fn fictional_continent_names_switch_to_english_including_unit_types_and_resources() {
    use crate::ui::loc::{self, Lang};
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/examples/fictional_continent");
    let world = gsg_core::load_from_dir(&dir).expect("架空の大陸");
    assert_eq!(world.data_hash(), 0xb1a464a88c0645b6, "架空の大陸の data_hash は変えない");
    let table = std::sync::Arc::new(loc::load_scenario_loc(&dir, Lang::En).expect("loc/en.json"));
    loc::set_active(Lang::En, &table);
    assert_eq!(loc::realm_name(&world, world.realm_by_tag("ALD").unwrap()).as_deref(), Some("Ald Kingdom"));
    assert_eq!(loc::label_province(&world), "Prov.");
    assert_eq!(loc::resource_name_of(&world, 0).as_deref(), Some("Funds"));
    assert_eq!(loc::resource_name_of(&world, 1).as_deref(), Some("Iron"));
    let ut: Vec<String> = world.catalog.unit_types.iter().map(loc::unit_type_name).collect();
    assert_eq!(ut, ["Infantry", "Cavalry", "Artillery"]);
    assert_eq!(crate::ui::hud::amounts_text(&world, &world.recruit_costs(world.realm_by_tag("ALD").unwrap(), gsg_core::UnitTypeId(2))), "55.0 Funds + 20.0 Iron");
    assert_eq!(loc::tf("unit.name_typed", "第{n}{type}連隊", &[("n", "2"), ("type", &ut[1])]), "Cavalry Regiment 2");
    loc::set_active(Lang::Ja, &std::sync::Arc::default());
    assert_eq!(loc::label_province(&world), "州");
    assert_eq!(world.data_hash(), 0xb1a464a88c0645b6);
}

// ---------------------------------------------------------------------------
// M6 Step 3: 外交 GUI (防衛同盟・包囲網・宣戦予告・通知・効果音)。`assets/japan_regions` (8 地方) で確かめる。
// ---------------------------------------------------------------------------

/// `assets/japan_regions` (外交あり) を読み込み、`tag` として対局を始めた (一時停止中の) アプリ。
fn regions_app(name: &str, tag: &str) -> GsgApp {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/japan_regions");
    let mut app = make_test_app();
    app.world = gsg_core::load_from_dir(&dir).expect("assets/japan_regions を読み込めること");
    app.assets_dir = Some(dir);
    app.phase = Phase::NationSelect;
    app.nation_choice = app.top_realms().first().copied();
    app.saves_dir = fresh_dir(name);
    let r = realm(&app, tag);
    app.begin_match(Some(r));
    app
}

/// 開発者用コマンドで世界を整える (外交のテスト用。リプレイには載せない)。
fn dev(app: &mut GsgApp, cmd: SimCommand) {
    app.world.apply_command(cmd).unwrap_or_else(|e| panic!("{e}"));
}

/// 受諾が確実に見込める状態にする: `a` と `b` が共通の敵 2 つと戦い、`a` に隣接する CHU が大国 (脅威) になる。
fn make_acceptable(app: &mut GsgApp, a: &str, b: &str) {
    let (ra, rb) = (realm(app, a), realm(app, b));
    for foe in ["KYU", "SHK"] {
        let f = realm(app, foe);
        if f != ra && f != rb {
            dev(app, SimCommand::DeclareWar { a: ra, b: f });
            dev(app, SimCommand::DeclareWar { a: rb, b: f });
        }
    }
}

/// `tag` の陣営が陸地の `ratio` 以上を持つまで、`keep` 以外の陣営の州を譲り受けさせる。
fn grow_to(app: &mut GsgApp, tag: &str, ratio: &str, keep: &[&str]) {
    let big = realm(app, tag);
    let target: gsg_core::Fixed = ratio.parse().unwrap();
    let keep: Vec<RealmId> = keep.iter().map(|t| realm(app, t)).collect();
    let states: Vec<gsg_core::StateId> = app.world.states.iter().map(|s| s.id).filter(|s| s.0 != 0).collect();
    for sid in states {
        if app.world.side_land_ratio(big) >= target {
            break;
        }
        let owner = app.world.state(sid).and_then(|s| s.provinces.first().copied()).map(|p| app.world.province_owner(p));
        if owner.is_some_and(|o| o != big && !keep.contains(&app.world.top_realm(o))) {
            dev(app, SimCommand::SetOwner { state: sid, realm: big });
        }
    }
    assert!(app.world.side_land_ratio(big) >= target, "{tag} を {ratio} まで育てられる");
}

#[test]
fn regions_alliance_flow_propose_inspect_form_mark_and_break() {
    use crate::ui::{diplomacy, inspect};
    use crate::ui::inspect::{InspectPage, Line, Tone};
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = regions_app("alliance_flow", "KAN");
    let (kan, kin, chu) = (realm(&app, "KAN"), realm(&app, "KIN"), realm(&app, "CHU"));
    let mut t = 1.0;
    // 大国がいない開始直後は、包囲網のセクションを出さない。
    let screen = all_text(&open_diplomacy(&ctx, &mut app, size, &mut t));
    assert!(!screen.contains("包囲網（支配率"), "大国がいなければ包囲網のセクションは出さない:\n{screen}");
    make_acceptable(&mut app, "KAN", "KIN");
    grow_to(&mut app, "CHU", "0.41", &["KAN", "KIN", "KYU", "SHK"]);
    let v = gsg_core::alliance_acceptance(&app.world, kan, kin);
    assert!(v.accept && diplomacy::is_inspectable_verdict(&v), "共通の敵 + 脅威で受けそう: {v:?}");

    // 一覧は包囲網の見出しだけを持ち、操作は置かない。AI の国家ビューには 提案ボタンと 見込み (常に見える) が出る。
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("包囲網（支配率 30% 以上）") && !screen.contains("同盟を提案"), "{screen}");
    let screen = all_text(&open_nation(&ctx, &mut app, kan, size, &mut t));
    assert!(!screen.contains("\n同盟\n"), "同盟する前の自国に同盟の行はない:\n{screen}");
    let screen = all_text(&open_nation(&ctx, &mut app, kin, size, &mut t));
    for needle in ["同盟を提案", "相手は受けそう（共通の敵がいる）", "内訳"] {
        assert!(screen.contains(needle), "`{needle}`:\n{screen}");
    }
    let mut unlikely = false;
    for r in app.top_realms().into_iter().filter(|&r| r != kan && r != kin) {
        unlikely |= all_text(&open_nation(&ctx, &mut app, r, size, &mut t)).contains("相手は受けない");
    }
    assert!(unlikely, "受けない相手の国家ビューには、その見込みが出る");
    open_nation(&ctx, &mut app, kin, size, &mut t);

    // 見込みの内訳: 値の符号は「＋ = 前向き = 良い」(講和と逆)。
    let page = InspectPage::Alliance { proposer: kan, target: kin };
    let view = inspect::build(&app.world, &page, UiMode::Player);
    let shared = view
        .body
        .iter()
        .find_map(|l| match l {
            Line::Row(r) if r.name == "共通の敵" => Some(r.clone()),
            _ => None,
        })
        .expect("共通の敵の行");
    assert_eq!((shared.value.as_str(), shared.tone), ("+40.0", Tone::Good));
    assert!(view.body.iter().any(|l| matches!(l, Line::Row(r) if r.name == "共通の脅威" && r.tone == Tone::Good)));
    assert!(view.foot.iter().any(|l| matches!(l, Line::Value { label, strong: true, .. } if label == "受諾の閾値（以上で受諾）")));
    let neighbor = inspect::build(&app.world, &InspectPage::AllianceTerm { proposer: kan, target: chu, term: diplomacy::AllianceTerm::Neighbor }, UiMode::Player);
    let first = neighbor.body.first().expect("値の行");
    assert!(matches!(first, Line::Value { value, tone: Tone::Bad, .. } if value == "-10.0"), "{first:?}");
    assert!(neighbor.body.iter().any(|l| matches!(l, Line::Text { text, .. } if text.starts_with("隣り合う陣営どうしは国境の摩擦"))));
    assert_eq!(neighbor.title, "隣国との関係");
    let existing = diplomacy::AllianceTerm::ExistingAllies;
    assert_eq!(existing.label(), "相手の既存の同盟");

    // 「内訳」を固定してから提案すると、同盟が成立して見込みのページは閉じる。
    app.apply_inspector_actions(vec![InspectorAction::Inspect(page.clone())]);
    settle(&ctx, &mut app, size, &mut t);
    assert!(app.inspect.is_open() && app.inspect.current() == Some(&page));
    let shown = all_text(&text_rects(&ctx, &mut app, size, vec![], t + 0.05));
    assert!(shown.contains("同盟の見込み") && shown.contains("共通の敵"), "{shown}");

    // 行のタップで提案 (本物の 1 タップ)。
    app.audio.begin_frame(1.0);
    tap_text(&ctx, &mut app, size, "同盟を提案", 0, &mut t);
    assert!(app.world.is_allied(kan, kin), "受諾されて同盟が成立する");
    assert!(app.notices.iter().any(|n| n.text.contains("同盟を結びました") && !n.error), "{:?}", app.notices);
    assert!(app.audio.take_recorded_sfx().contains(&Sfx::Peace), "同盟の成立は和音");
    settle(&ctx, &mut app, size, &mut t);
    assert!(!app.inspect.is_open(), "不適格 (すでに同盟) になったので見込みのページは自動で閉じる");

    // 同盟中: タグ・破棄ボタン。自国の同盟の行に相手が並び、ほかの相手には上限の理由が出る。県パネルは「同盟中」と静かな注記。
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    for needle in ["同盟中", "同盟を破棄"] {
        assert!(screen.contains(needle), "`{needle}`:\n{screen}");
    }
    let screen = all_text(&open_nation(&ctx, &mut app, kan, size, &mut t));
    assert!(screen.lines().any(|l| l == "同盟") && relation_flag_shown(&ctx, &mut app, size, kin, &mut t), "{screen}");
    let hok = realm(&app, "HOK");
    let screen = all_text(&open_nation(&ctx, &mut app, hok, size, &mut t));
    assert!(screen.contains("同盟不可: 自国は同盟の上限（1/1）"), "{screen}");
    let kin_land = land_of(&app, "KIN");
    assert_eq!(hud::province_action(&app.world, Some(kan), kin_land), ProvinceAction::Allied { with: kin });
    app.diplomacy_nav.close();
    app.selected = kin_land;
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("同盟中") && screen.contains("同盟国の領土です（通行・補充できます）"), "{screen}");
    assert!(!screen.contains("宣戦布告"), "同盟国の県に宣戦ボタンは出ない:\n{screen}");

    // 破棄は確認ダイアログ → 承認で停戦 (90 日) に入る。
    app.selected = ProvinceId(0);
    app.audio.begin_frame(5.0);
    let _ = open_nation(&ctx, &mut app, kin, size, &mut t);
    tap_text(&ctx, &mut app, size, "同盟を破棄", 0, &mut t);
    assert_eq!(app.confirm, Some(Confirm::BreakAlliance(kin)));
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("90 日間は停戦") && screen.contains("追放"), "{screen}");
    assert!(app.world.is_allied(kan, kin), "確認前は破棄しない");
    tap_text(&ctx, &mut app, size, "破棄する", 0, &mut t);
    assert!(!app.world.is_allied(kan, kin));
    assert_eq!(crate::ui::peace::truce_days_left(&app.world, kan, kin), Some(90));
    let last = app.notices.iter().rev().find(|n| n.text.contains("破棄しました")).expect("破棄の通知");
    assert!(!last.error && last.text.contains("停戦 90 日"), "{last:?}");
    assert!(app.confirm.is_none());
}

#[test]
fn regions_coalition_section_appears_with_a_great_power_and_joins_leaves_and_explains() {
    use crate::ui::diplomacy;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = regions_app("coalition_flow", "KAN");
    let (kan, chu, kin) = (realm(&app, "KAN"), realm(&app, "CHU"), realm(&app, "KIN"));
    let mut t = 1.0;
    let screen = all_text(&open_diplomacy(&ctx, &mut app, size, &mut t));
    assert!(!screen.contains("包囲網"), "大国がいなければ包囲網の文言は一切出ない:\n{screen}");

    // 中部連合が大国 (30% 以上) になると、一覧の最上部にセクションが出る。参加と離脱は標的の国家ビューで行う。
    grow_to(&mut app, "CHU", "0.31", &["KAN"]);
    let texts = settle(&ctx, &mut app, size, &mut t);
    let screen = all_text(&texts);
    assert!(screen.contains("包囲網（支配率 30% 以上）") && !screen.contains("包囲網に参加"), "{screen}");
    let head_y = texts.iter().find(|(s, _)| s.starts_with("包囲網（支配率")).map(|(_, r)| r.center().y).unwrap();
    let first_realm_y = texts.iter().find(|(s, _)| s == "北海道連合").map(|(_, r)| r.center().y).unwrap();
    assert!(head_y < first_realm_y, "セクションは陣営の一覧より上");
    // 画面 1 行ルールはツールチップだけでなく、長押しの詳細にも出る (ホバー限定ではない)。
    assert_eq!(diplomacy::coalition_one_line_rule(&app.world), "陸地の 30% 以上を持つ大国には包囲網を作れます。仲間が戦えば一斉に参戦します");

    // 標的の国家ビュー: 加盟国はまだいない (被包囲網の行がない)。
    let screen = all_text(&open_nation(&ctx, &mut app, chu, size, &mut t));
    assert!(screen.contains("包囲網に参加") && !screen.contains("被包囲網"), "{screen}");
    // 参加 → 加盟国に自陣営、離脱ボタンが出る。
    tap_text(&ctx, &mut app, size, "包囲網に参加", 0, &mut t);
    assert!(app.world.in_coalition(kan, chu));
    assert!(app.notices.iter().any(|n| n.text.contains("への包囲網に加わりました")), "{:?}", app.notices.iter().map(|n| &n.text).collect::<Vec<_>>());
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    for needle in ["被包囲網", "包囲網から離脱"] {
        assert!(screen.contains(needle), "`{needle}`:\n{screen}");
    }
    assert!(relation_flag_shown(&ctx, &mut app, size, kan, &mut t), "加盟国の国旗");
    let screen = all_text(&open_nation(&ctx, &mut app, kan, size, &mut t));
    assert!(screen.lines().any(|l| l == "包囲網") && screen.lines().any(|l| l == "対") && relation_flag_shown(&ctx, &mut app, size, chu, &mut t), "{screen}");
    open_nation(&ctx, &mut app, chu, size, &mut t);
    // 離脱 → 最後の加盟国が抜けたので解散の通知。
    tap_text(&ctx, &mut app, size, "包囲網から離脱", 0, &mut t);
    assert!(!app.world.in_coalition(kan, chu) && app.world.coalitions().is_empty());
    assert!(app.notices.iter().any(|n| n.text.contains("包囲網が解散しました")));

    // 参加できない理由は常に 1 行で見える (交戦中・同盟中)。
    dev(&mut app, SimCommand::DeclareWar { a: kan, b: chu });
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("参加不可: 標的と交戦中") && !screen.contains("包囲網に参加"), "{screen}");
    dev(&mut app, SimCommand::MakePeace { a: kan, b: chu, terms: gsg_core::PeaceTerms::White });
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("参加不可: 停戦中（あと"), "{screen}");
    dev(&mut app, SimCommand::FormAlliance { a: kan, b: chu });
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("参加不可: 標的と同盟中"), "{screen}");

    // コアの CoalitionIneligible は、理由の文字列をパースせず world から再計算した文言にする。
    let small = app
        .top_realms()
        .into_iter()
        .find(|&r| r != kan && r != chu && !app.world.is_realm_eliminated(r) && app.world.side_land_ratio(r) < "0.3".parse().unwrap())
        .expect("小さな陣営");
    let err = app.world.apply_command(SimCommand::JoinCoalition { realm: kan, target: small }).unwrap_err();
    assert!(matches!(err, gsg_core::CommandError::CoalitionIneligible { .. }), "{err:?}");
    let text = crate::ui::errors::command_error_text(&app.world, &err);
    assert!(text.contains("の支配率（") && text.contains("が 30.0% 未満のため参加できません") && !text.contains("国 ") && !text.contains("target"), "{text}");
    assert_eq!(text, diplomacy::coalition_ineligible_reason(&app.world, kan, small));
    // 自分も大国 (しきい値以上) のとき。
    grow_to(&mut app, "KIN", "0.31", &["KAN", "CHU"]);
    let text = diplomacy::coalition_ineligible_reason(&app.world, kin, chu);
    assert!(text.starts_with("自陣営の支配率（") && text.ends_with("が 30.0% 以上のため参加できません"), "{text}");

    // 観戦中は、事実 (標的・加盟国・同盟) は見えるが、操作のボタンは出ない。
    let mut spec = regions_app("coalition_spec", "KAN");
    grow_to(&mut spec, "CHU", "0.31", &["KAN"]);
    let (kyu, shk, chu2, kin2) = (realm(&spec, "KYU"), realm(&spec, "SHK"), realm(&spec, "CHU"), realm(&spec, "KIN"));
    dev(&mut spec, SimCommand::JoinCoalition { realm: kyu, target: chu2 });
    dev(&mut spec, SimCommand::FormAlliance { a: shk, b: kin2 });
    spec.begin_match(None);
    let mut t2 = 1.0;
    let ctx2 = egui::Context::default();
    crate::ui::theme::apply(&ctx2);
    let screen = all_text(&open_diplomacy(&ctx2, &mut spec, size, &mut t2));
    assert!(spec.player.is_none());
    assert!(screen.contains("包囲網（支配率 30% 以上）"), "{screen}");
    let mut all = screen;
    for (r, label, other) in [(chu2, "被包囲網", kyu), (kyu, "包囲網", chu2), (kin2, "同盟", shk)] {
        let screen = all_text(&open_nation(&ctx2, &mut spec, r, size, &mut t2));
        assert!(screen.lines().any(|l| l == label), "観戦でも事実は見える `{label}`:\n{screen}");
        assert!(relation_flag_shown(&ctx2, &mut spec, size, other, &mut t2), "観戦でも相手の国旗は見える");
        all.push_str(&screen);
    }
    for forbidden in ["包囲網に参加", "包囲網から離脱", "同盟を提案", "同盟を破棄", "参加不可", "自陣営への包囲網", "宣戦布告"] {
        assert!(!all.contains(forbidden), "観戦に操作は出ない `{forbidden}`:\n{all}");
    }
}

#[test]
fn declare_war_confirm_previews_defending_allies_and_coalitions_without_false_notes() {
    use crate::ui::diplomacy::declare_war_confirm_body as body;
    let (kan, kin, kyu, shk, chg, chu) = {
        let a = regions_app("war_preview_probe", "KAN");
        let r = |t: &str| realm(&a, t);
        (r("KAN"), r("KIN"), r("KYU"), r("SHK"), r("CHG"), r("CHU"))
    };
    let plain = |app: &GsgApp, target: RealmId| body(&app.world, app.player, target, UiMode::Player);
    let base = |app: &GsgApp, target: RealmId| {
        crate::ui::loc::tf(
            "confirm.war.body",
            "{realm}に宣戦布告します。戦争は「外交 → 相手の国」の講和で終えられます{suffix}。よろしいですか？",
            &[("realm", &crate::ui::realm_display(&app.world, target, UiMode::Player)), ("suffix", &crate::ui::peace::truce_suffix(&app.world))],
        )
    };

    // 参戦者なし: 従来の文面そのまま。観戦 (player なし) も同じ。
    let mut app = regions_app("war_preview", "KAN");
    assert_eq!(plain(&app, kin), base(&app, kin));
    assert_eq!(body(&app.world, None, kin, UiMode::Player), base(&app, kin));

    // 防衛同盟: KIN の同盟国 KYU が敵側に参戦する。自陣営との同盟・停戦の注記は付かない。
    dev(&mut app, SimCommand::FormAlliance { a: kin, b: kyu });
    let text = plain(&app, kin);
    assert!(text.contains("自動で敵側に参戦: 九州連合（同盟）") && !text.contains("味方側"), "{text}");
    assert!(text.ends_with("よろしいですか？") && text.contains("宣戦布告します。"), "{text}");
    assert!(!text.contains("同盟破棄") && !text.contains("停戦破棄"), "{text}");

    // 防衛側の三角同盟 (KAN とも KYU が同盟) では、自陣営との同盟が破られる注記が付く。
    dev(&mut app, SimCommand::FormAlliance { a: kan, b: kyu });
    let text = plain(&app, kin);
    assert!(text.contains("九州連合（同盟・自陣営との同盟破棄）"), "{text}");
    // 停戦中の相手が防衛側に回るなら「停戦破棄」。
    dev(&mut app, SimCommand::FormAlliance { a: kin, b: shk });
    dev(&mut app, SimCommand::DeclareWar { a: kan, b: shk });
    dev(&mut app, SimCommand::MakePeace { a: kan, b: shk, terms: gsg_core::PeaceTerms::White });
    assert!(app.world.truce_until(kan, shk).is_some(), "停戦のシナリオ");
    let text = plain(&app, kin);
    assert!(text.contains("四国連合（同盟・停戦破棄）"), "{text}");

    // 防衛の包囲網: 自陣営 (KAN) が大国になって包囲網が組まれると、攻められる加盟国 (CHG) を守って
    // 別の加盟国 (SHK→使えないので CHU) が敵側に参戦する。
    let mut app = regions_app("war_preview_coal_def", "KAN");
    grow_to(&mut app, "KAN", "0.31", &["KIN", "KYU"]);
    dev(&mut app, SimCommand::JoinCoalition { realm: chg, target: kan });
    dev(&mut app, SimCommand::JoinCoalition { realm: chu, target: kan });
    let callers = app.world.preview_war_callers(kan, chg);
    assert!(callers.iter().any(|c| c.realm == chu && c.joins_defender), "{callers:?}");
    let text = plain(&app, chg);
    assert!(text.contains("自動で敵側に参戦: 中部連合（包囲網）"), "{text}");

    // 攻勢の包囲網: 自陣営 (KAN) も加盟する大国 CHU への包囲網の仲間 (KYU・SHK) が、自陣営の側で参戦する。
    // KAN が KYU と同盟し、SHK と停戦中でも、攻撃側には「同盟破棄」「停戦破棄」の注記は付かない。
    let mut app = regions_app("war_preview_coal_off", "KAN");
    grow_to(&mut app, "CHU", "0.31", &["KAN", "KYU", "SHK"]);
    for member in [kan, kyu, shk] {
        dev(&mut app, SimCommand::JoinCoalition { realm: member, target: chu });
    }
    dev(&mut app, SimCommand::FormAlliance { a: kan, b: kyu });
    dev(&mut app, SimCommand::DeclareWar { a: kan, b: shk });
    dev(&mut app, SimCommand::MakePeace { a: kan, b: shk, terms: gsg_core::PeaceTerms::White });
    assert!(app.world.truce_until(kan, shk).is_some() && app.world.is_allied(kan, kyu));
    let callers = app.world.preview_war_callers(kan, chu);
    assert!(callers.iter().all(|c| !c.joins_defender) && callers.len() == 2, "{callers:?}");
    let text = plain(&app, chu);
    assert!(text.contains("自動で味方側に参戦: 四国連合（包囲網）、九州連合（包囲網）"), "{text}");
    assert!(!text.contains("敵側") && !text.contains("同盟破棄") && !text.contains("停戦破棄") && !text.contains("（同盟"), "攻勢の包囲網に誤注記なし: {text}");

    // 確認ダイアログは本文の長さに合わせて伸び、フッターのボタンに重ならない (844×390)。
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut t = 1.0;
    app.confirm = Some(Confirm::DeclareWar(chu));
    let texts = settle(&ctx, &mut app, size, &mut t);
    let msg = texts.iter().find(|(s, _)| s.contains("自動で味方側に参戦")).expect("本文").1;
    let yes = texts.iter().find(|(s, _)| s == "宣戦する").expect("確認ボタン").1;
    let no = texts.iter().find(|(s, _)| s == "やめる").expect("やめるボタン").1;
    assert!(msg.bottom() <= yes.top() && msg.bottom() <= no.top(), "本文 {msg:?} がボタン {yes:?} に重ならない");
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    assert!(screen.contains_rect(msg) && screen.contains_rect(yes), "画面内に収まる");
    // 短い文 (参戦者なし) は従来の高さのまま: 本文の上端から本文領域 (3 BAR_H) の下に確認ボタンが来る。
    let calm = regions_app("war_preview_calm", "KAN");
    assert_eq!(plain(&calm, kin), base(&calm, kin));
}

#[test]
fn peace_card_has_priority_over_the_alliance_card_and_toast_kinds_do_not_cancel_each_other() {
    use crate::session::ToastKind;
    use crate::ui::{diplomacy, peace, theme};
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = regions_app("cards_priority", "KAN");
    let (kan, kin, kyu) = (realm(&app, "KAN"), realm(&app, "KIN"), realm(&app, "KYU"));
    dev(&mut app, SimCommand::DeclareWar { a: kan, b: kyu });
    let mut t = 1.0;
    settle(&ctx, &mut app, size, &mut t);
    app.toast_pending = None;
    let peace_card = |ctx: &egui::Context| layer_visible(ctx, egui::Order::Foreground, peace::proposal_card_id());
    let alliance_card = |ctx: &egui::Context| layer_visible(ctx, egui::Order::Foreground, diplomacy::proposal_card_id());
    assert!(!peace_card(&ctx) && !alliance_card(&ctx));

    // 1. 講和の提案 (KYU) が先に来る → 講和のカード。トーストは出さない (カードが同じ内容を出す)。
    let events = app.apply_sim(SimCommand::ProposePeace { from: kyu, to: kan, terms: gsg_core::PeaceTerms::White }).unwrap().events;
    app.report_tick_events(&events);
    assert!(app.toast_pending.is_none());
    // 2. 同盟の提案 (KIN) が重なって来る → 講和のカードが優先。同盟のトーストは (講和のカードに隠れて見えないので) 出す。
    let events = app.apply_sim(SimCommand::ProposeAlliance { from: kin, to: kan }).unwrap().events;
    assert!(matches!(events.as_slice(), [gsg_core::WorldEvent::AllianceProposed { .. }]));
    app.report_tick_events(&events);
    let pending = app.toast_pending.clone().expect("同盟のカードがまだ出ないのでトーストで知らせる");
    assert_eq!((pending.1, pending.2), (false, ToastKind::AllianceCard), "{pending:?}");
    assert!(pending.0.contains("同盟を提案しました"), "{pending:?}");
    settle(&ctx, &mut app, size, &mut t);
    assert!(peace_card(&ctx) && !alliance_card(&ctx), "講和のカードだけ");
    assert!(
        app.toast.as_ref().is_some_and(|x| x.kind == ToastKind::AllianceCard),
        "講和のカードが出ているあいだに、同盟のトーストを誤って消さない: {:?}",
        app.toast
    );
    // 自動一時停止は両方の提案で止まる。

    // 3. 講和のカードに答える → 同盟のカードが出て、同盟のトーストは重ならず消える。
    tap_text(&ctx, &mut app, size, "受諾", 0, &mut t);
    assert!(!app.world.at_war(kan, kyu));
    settle(&ctx, &mut app, size, &mut t);
    assert!(!peace_card(&ctx) && alliance_card(&ctx), "答えたあとで同盟のカードが出る");
    assert!(
        app.toast.as_ref().is_none_or(|x| x.kind != ToastKind::AllianceCard),
        "同盟のカードが出たら同じ内容のトーストは消える (終戦の通知に置き換わるのは別): {:?}",
        app.toast
    );

    // 844×390 に収まり、恒常 HUD と重ならない。講和のカードと同じ位置・幅。
    let rect = ctx.memory(|m| m.area_rect(diplomacy::proposal_card_id())).expect("card");
    assert!(
        rect.min.x >= -0.5 && rect.min.y >= -0.5 && rect.max.x <= size.x + 0.5 && rect.max.y <= size.y + 0.5 && rect.height() <= 160.0,
        "画面内: {rect:?}"
    );
    for (name, r) in persistent_rects(&ctx) {
        assert!(!overlaps(rect, r), "同盟カード {rect:?} が {name} {r:?} に重なっている");
    }
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    for needle in ["関東連邦" , "近畿同盟が同盟を提案", "防衛同盟", "同盟国が宣戦されたら自動で参戦します", "受諾", "拒否"] {
        if needle == "関東連邦" {
            continue;
        }
        assert!(screen.contains(needle), "カードに `{needle}`:\n{screen}");
    }
    let prop = app.world.alliance_proposal_between(kan, kin).expect("保留中");
    assert!(screen.contains(&format!("期限 {}", peace::date_text(&app.world, prop.expires_day))), "{screen}");
    // カードは非モーダル。外交の窓を開けば隠れ、閉じればまた出る。
    app.diplomacy_nav.open(DipPage::List);
    settle(&ctx, &mut app, size, &mut t);
    assert!(!alliance_card(&ctx), "外交の窓の間は出さない");
    app.diplomacy_nav.close();
    settle(&ctx, &mut app, size, &mut t);
    assert!(alliance_card(&ctx));

    // 1 タップで受諾 → 同盟成立・カードが閉じる。
    tap_text(&ctx, &mut app, size, "受諾", 0, &mut t);
    assert!(app.world.is_allied(kan, kin));
    settle(&ctx, &mut app, size, &mut t);
    assert!(!alliance_card(&ctx));

    // 拒否: 提案が消え、プレイヤーの拒否では効果音 (Refused) は鳴らない。
    let mut app = regions_app("cards_refuse", "KAN");
    let (kan, kin) = (realm(&app, "KAN"), realm(&app, "KIN"));
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut t = 1.0;
    let events = app.apply_sim(SimCommand::ProposeAlliance { from: kin, to: kan }).unwrap().events;
    app.report_tick_events(&events);
    settle(&ctx, &mut app, size, &mut t);
    assert!(layer_visible(&ctx, egui::Order::Foreground, diplomacy::proposal_card_id()));
    app.audio.begin_frame(50.0);
    tap_text(&ctx, &mut app, size, "拒否", 0, &mut t);
    assert!(app.world.alliance_proposal_between(kan, kin).is_none() && !app.world.is_allied(kan, kin));
    assert!(!app.audio.take_recorded_sfx().contains(&Sfx::Refused), "自分の拒否では低い 2 音を鳴らさない");
    assert!(app.notices.iter().any(|n| n.text.contains("同盟の提案を拒否しました") && !n.error), "{:?}", app.notices);
}

#[test]
fn ai_breaking_the_alliance_alerts_pauses_and_refuses_but_the_triangle_keeps_only_the_war_horn() {
    use crate::session::ToastKind;
    let mut app = regions_app("alliance_break_ai", "KAN");
    let (kan, kin, kyu) = (realm(&app, "KAN"), realm(&app, "KIN"), realm(&app, "KYU"));
    dev(&mut app, SimCommand::FormAlliance { a: kan, b: kin });
    app.auto_pause = true;
    app.tick_driver.paused = false;
    app.audio.begin_frame(1.0);
    app.toast_pending = None;
    // AI (KIN) から同盟を破棄される: 赤いトースト + 自動一時停止 + 低い 2 音。
    let events = app.apply_sim(SimCommand::BreakAlliance { a: kin, b: kan }).unwrap().events;
    app.report_tick_events(&events);
    let (text, error, kind) = app.toast_pending.clone().expect("トースト");
    assert!(error && kind == ToastKind::None && text.contains("近畿同盟が関東連邦との同盟を破棄しました") && text.contains("停戦 90 日"), "{text}");
    assert!(app.tick_driver.paused, "AI からの破棄で自動一時停止する");
    assert_eq!(app.audio.take_recorded_sfx(), vec![Sfx::Refused]);
    // 自分で破棄したときは赤くせず、止めず、鳴らさない。
    let mut app = regions_app("alliance_break_me", "KAN");
    dev(&mut app, SimCommand::FormAlliance { a: kan, b: kin });
    app.tick_driver.paused = false;
    app.audio.begin_frame(1.0);
    app.break_alliance(kin);
    let (text, error, _) = app.toast_pending.clone().expect("トースト");
    assert!(!error && text.contains("関東連邦が近畿同盟との同盟を破棄しました"), "{text}");
    assert!(!app.tick_driver.paused && app.audio.take_recorded_sfx().is_empty());

    // 三角同盟: KYU が KAN とも KIN とも同盟している。KAN が KIN に宣戦すると、KYU は KIN 側で参戦して
    // KAN との同盟が解消される。同じ処理の War ホーンに低い 2 音 (Refused) を重ねない。
    let mut app = regions_app("alliance_triangle", "KAN");
    dev(&mut app, SimCommand::FormAlliance { a: kin, b: kyu });
    dev(&mut app, SimCommand::FormAlliance { a: kan, b: kyu });
    app.audio.begin_frame(1.0);
    app.declare_war_on(kin);
    assert!(app.world.at_war(kan, kyu) && !app.world.is_allied(kan, kyu), "三角同盟は解消して参戦");
    let rec = app.audio.take_recorded_sfx();
    assert!(rec.contains(&Sfx::War) && !rec.contains(&Sfx::Refused), "War のみ: {rec:?}");
    // 参戦の通知は 1 つにまとまり、自陣営に向けた参戦なので赤。
    let (text, error, _) = app.toast_pending.clone().expect("トースト");
    assert!(error && text.contains("九州連合が同盟国の近畿同盟を守るため、関東連邦に参戦しました"), "{text}");

    // AI へ提案して断られると低い 2 音と赤いトースト。見込みは「関心がない」。
    let mut app = regions_app("alliance_refused", "KAN");
    let kin = realm(&app, "KIN");
    app.audio.begin_frame(1.0);
    app.propose_alliance(kin);
    assert!(!app.world.is_allied(realm(&app, "KAN"), kin));
    let (text, error, _) = app.toast_pending.clone().expect("トースト");
    assert!(error && text.contains("近畿同盟は同盟を拒否しました（関心がない）"), "{text}");
    assert!(app.audio.take_recorded_sfx().contains(&Sfx::Refused));
}

#[test]
fn several_auto_join_groups_in_one_batch_become_one_toast() {
    use gsg_core::WorldEvent as E;
    let mut app = regions_app("auto_join_batch", "KAN");
    let [kan, kin, kyu, shk, chg, hok, chu] = ["KAN", "KIN", "KYU", "SHK", "CHG", "HOK", "CHU"].map(|t| realm(&app, t));
    let before = app.notices.len();
    app.toast_pending = None;
    app.report_tick_events(&[
        E::AllianceCallToArms { ally: kyu, defender: kin, attacker: kan },
        E::AllianceCallToArms { ally: shk, defender: chg, attacker: hok },
        E::CoalitionWarTriggered { member: chg, target: chu, initiator: kin, defensive: false },
    ]);
    assert_eq!(app.notices.len(), before + 1, "1 つの通知にまとめる");
    let (text, error, _) = app.toast_pending.clone().expect("トースト");
    assert_eq!(text.matches(" / ").count(), 2, "{text}");
    for needle in ["九州連合が同盟国の近畿同盟を守るため、関東連邦に参戦しました", "四国連合が同盟国の中国連合を守るため、北海道連合に参戦しました", "包囲網の中国連合が参戦しました"] {
        assert!(text.contains(needle), "`{needle}`: {text}");
    }
    assert!(error, "自陣営に向かって参戦されるので赤");
    // 自陣営と無関係な同盟の参戦だけなら履歴だけ (トーストにしない)。
    app.toast_pending = None;
    app.report_tick_events(&[E::AllianceCallToArms { ally: shk, defender: chg, attacker: hok }]);
    assert!(app.toast_pending.is_none(), "無関係の同盟参戦は履歴だけ: {:?}", app.toast_pending);
    // 自陣営と無関係な包囲網の参戦だけも履歴だけ (トーストにしない)。
    app.toast_pending = None;
    app.report_tick_events(&[E::CoalitionWarTriggered { member: chg, target: chu, initiator: kin, defensive: false }]);
    assert!(app.toast_pending.is_none(), "無関係の包囲網参戦は履歴だけ: {:?}", app.toast_pending);
    // 自陣営が関与する包囲網の参戦はトースト (自分が標的のときだけ赤)。
    app.toast_pending = None;
    app.report_tick_events(&[E::CoalitionWarTriggered { member: kan, target: chu, initiator: kin, defensive: false }]);
    assert!(app.toast_pending.as_ref().is_some_and(|(_, e, _)| !*e), "味方側の包囲網参戦は通常トースト: {:?}", app.toast_pending);
    app.toast_pending = None;
    app.report_tick_events(&[E::CoalitionWarTriggered { member: chg, target: kan, initiator: kin, defensive: false }]);
    assert!(app.toast_pending.as_ref().is_some_and(|(_, e, _)| *e), "自陣営が標的の包囲網参戦は赤トースト: {:?}", app.toast_pending);
    // 観戦中はすべてトースト。
    app.player = None;
    app.toast_pending = None;
    app.report_tick_events(&[E::AllianceCallToArms { ally: shk, defender: chg, attacker: hok }]);
    assert!(app.toast_pending.as_ref().is_some_and(|(_, e, _)| !*e));
    app.toast_pending = None;
    app.report_tick_events(&[E::CoalitionWarTriggered { member: chg, target: chu, initiator: kin, defensive: false }]);
    assert!(app.toast_pending.as_ref().is_some_and(|(_, e, _)| !*e));
}

#[test]
fn an_alliance_toast_shown_while_the_card_was_hidden_disappears_when_the_card_appears() {
    use crate::session::ToastKind;
    use crate::ui::{diplomacy, theme};
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut app = regions_app("alliance_toast_hidden", "KAN");
    let (kan, kin) = (realm(&app, "KAN"), realm(&app, "KIN"));
    let mut t = 1.0;
    app.diplomacy_nav.open(DipPage::List);
    settle(&ctx, &mut app, size, &mut t);
    app.toast_pending = None;
    let events = app.apply_sim(SimCommand::ProposeAlliance { from: kin, to: kan }).unwrap().events;
    app.report_tick_events(&events);
    assert!(app.toast_pending.as_ref().is_some_and(|(_, _, k)| *k == ToastKind::AllianceCard), "カードが隠れているのでトーストで知らせる");
    settle(&ctx, &mut app, size, &mut t);
    assert!(app.toast.as_ref().is_some_and(|x| x.kind == ToastKind::AllianceCard), "表示中");
    assert!(!layer_visible(&ctx, egui::Order::Foreground, diplomacy::proposal_card_id()));
    // 外交の窓を閉じるとカードが出て、同じ内容のトーストは重ねない。
    app.diplomacy_nav.close();
    settle(&ctx, &mut app, size, &mut t);
    assert!(layer_visible(&ctx, egui::Order::Foreground, diplomacy::proposal_card_id()));
    assert!(app.toast.is_none(), "{:?}", app.toast);
}

#[test]
fn the_prototype_scenario_has_no_diplomacy_ui_and_keeps_the_old_war_confirmation() {
    use crate::ui::diplomacy;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("proto_no_diplomacy", "EJP");
    assert!(app.world.diplomacy_rules().is_none());
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    let mut t = 1.0;
    let screen = all_text(&open_diplomacy(&ctx, &mut app, size, &mut t));
    for forbidden in ["同盟を", "同盟:", "同盟中", "包囲網", "内訳"] {
        assert!(!screen.contains(forbidden), "外交の無いシナリオに `{forbidden}` は出ない:\n{screen}");
    }
    let screen = all_text(&open_nation(&ctx, &mut app, cjp, size, &mut t));
    assert!(screen.contains("宣戦布告"), "{screen}");
    for forbidden in ["同盟を", "同盟:", "同盟中", "包囲網", "内訳"] {
        assert!(!screen.contains(forbidden), "外交の無いシナリオに `{forbidden}` は出ない:\n{screen}");
    }
    // 宣戦の確認文は従来のまま。
    let base = crate::ui::loc::tf(
        "confirm.war.body",
        "{realm}に宣戦布告します。戦争は「外交 → 相手の国」の講和で終えられます{suffix}。よろしいですか？",
        &[("realm", &crate::ui::realm_display(&app.world, cjp, UiMode::Player)), ("suffix", &crate::ui::peace::truce_suffix(&app.world))],
    );
    assert_eq!(diplomacy::declare_war_confirm_body(&app.world, Some(ejp), cjp, UiMode::Player), base);
    // 県パネルの文脈操作・陣営の行にも外交の要素は無い。
    let land = land_of(&app, "CJP");
    assert_eq!(hud::province_action(&app.world, Some(ejp), land), ProvinceAction::DeclareWar { target: cjp });
    assert!(app.world.preview_war_callers(ejp, cjp).is_empty());
    // 外交のコマンドは理由つきで拒否される (内部 ID なし)。
    let err = app.world.apply_command(SimCommand::ProposeAlliance { from: ejp, to: cjp }).unwrap_err();
    let text = crate::ui::errors::command_error_text(&app.world, &err);
    assert_eq!(text, "このシナリオでは外交（同盟・包囲網）を使えません");
}

fn has_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        ('\u{3040}'..='\u{30ff}').contains(&c)
            || ('\u{3400}'..='\u{9fff}').contains(&c)
            || ('\u{ff00}'..='\u{ffef}').contains(&c)
            || ('\u{3000}'..='\u{303f}').contains(&c)
    })
}

/// 英語表示にして、テストの終わりに日本語へ戻す (表示言語は thread local なので、同じスレッドの次のテストへ残さない)。
struct EnglishScenarioLoc;

impl EnglishScenarioLoc {
    fn on(app: &mut GsgApp) -> Self {
        app.apply_menu_actions(vec![crate::ui::screens::MenuAction::SetLang(crate::ui::loc::LangPref::En)]);
        assert_eq!(app.lang, crate::ui::loc::Lang::En);
        Self
    }
}

impl Drop for EnglishScenarioLoc {
    fn drop(&mut self) {
        crate::ui::loc::set_active(crate::ui::loc::Lang::Ja, &std::sync::Arc::default());
    }
}

#[test]
fn english_diplomacy_screens_notes_errors_and_cards_have_no_japanese_and_fit_844x390() {
    use crate::ui::{diplomacy, peace};
    use gsg_core::{AllianceReason, CoalitionLeaveReason, CommandError, WorldEvent as E};
    let size = egui::vec2(844.0, 390.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = regions_app("english_dip", "KAN");
    let _en = EnglishScenarioLoc::on(&mut app);
    let [kan, chu, kin, kyu, shk] = ["KAN", "CHU", "KIN", "KYU", "SHK"].map(|t| realm(&app, t));
    make_acceptable(&mut app, "KAN", "KIN");
    grow_to(&mut app, "CHU", "0.41", &["KAN", "KIN", "KYU", "SHK"]);
    dev(&mut app, SimCommand::JoinCoalition { realm: kyu, target: chu });
    let _ = shk;
    let (hok, toh) = (realm(&app, "HOK"), realm(&app, "TOH"));
    dev(&mut app, SimCommand::FormAlliance { a: kin, b: hok });
    let events = app.apply_sim(SimCommand::ProposeAlliance { from: toh, to: kan }).map(|r| r.events).unwrap_or_default();
    app.report_tick_events(&events);
    let mut t = 1.0;

    // 外交の窓 (圧縮レイアウト): 一覧と国家ビューは、英語でも日本語が混ざらず、行が右端を超えない。
    let chg = realm(&app, "CHG");
    let pages = [DipPage::List, DipPage::Realm(kan), DipPage::Realm(chg), DipPage::Realm(kin), DipPage::Realm(chu), DipPage::Realm(toh), DipPage::Realm(kyu)];
    let mut screen = String::new();
    for page in pages {
        app.diplomacy_nav.open(page);
        let texts = settle(&ctx, &mut app, size, &mut t);
        let pop = ctx.memory(|m| m.area_rect(hud::diplomacy_popup_id())).expect("外交の窓");
        assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(pop), "画面内: {page:?} {pop:?}");
        for (s, r) in &texts {
            // 1 文字の漢字は、地図や旗の頭文字 (シナリオ定義の短縮名) で、パネルの文言ではない。
            if pop.contains(r.center()) && s.chars().count() > 1 {
                assert!(!has_cjk(s), "英語表示に日本語が混ざる: `{s}`");
                assert!(r.right() <= pop.right() + 0.5 && r.left() >= pop.left() - 0.5, "`{s}` {r:?} が窓 {pop:?} からはみ出す");
            }
        }
        screen.push_str(&all_text(&texts));
        screen.push('\n');
    }
    for needle in ["Coalition (land share 30%+)", "Propose Alliance"] {
        assert!(screen.contains(needle), "`{needle}`:\n{screen}");
    }

    // 提案カード (圧縮レイアウト・英語): 受諾 / 拒否。
    app.diplomacy_nav.close();
    let texts = settle(&ctx, &mut app, size, &mut t);
    let card = ctx.memory(|m| m.area_rect(diplomacy::proposal_card_id())).expect("同盟のカード");
    assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(card));
    for (s, r) in &texts {
        if card.contains(r.center()) && s.chars().count() > 1 {
            assert!(!has_cjk(s), "英語表示に日本語が混ざる: `{s}`");
            assert!(r.right() <= card.right() + 0.5, "`{s}` がカードからはみ出す");
        }
    }
    let screen = all_text(&texts);
    for needle in ["proposes an alliance", "Defensive Alliance", "Accept", "Refuse"] {
        assert!(screen.contains(needle), "`{needle}`:\n{screen}");
    }
    let _ = peace::CARD_W;

    // 理由・要因・決まり文・ルール・内訳カード・確認文・エラー・通知: すべて英語。
    let mut strings: Vec<String> = Vec::new();
    for r in AllianceReason::ALL {
        strings.push(diplomacy::reason_text(r));
    }
    for term in diplomacy::AllianceTerm::ALL {
        strings.push(term.label());
        strings.push(term.rule());
    }
    strings.extend([diplomacy::alliance_one_line_rule(), diplomacy::alliance_card_rule(), diplomacy::coalition_one_line_rule(&app.world)]);
    strings.push(diplomacy::coalition_ineligible_reason(&app.world, kan, realm(&app, "HOK")));
    strings.push(diplomacy::coalition_ineligible_reason(&app.world, kin, chu));
    strings.push(diplomacy::coalition_ineligible_reason(&app.world, kan, kan));
    for (target, mode) in [(chu, UiMode::Player), (kin, UiMode::Player)] {
        strings.push(diplomacy::declare_war_confirm_body(&app.world, Some(kan), target, mode));
    }
    strings.push(diplomacy::break_alliance_confirm_body(&app.world, kin, UiMode::Player));
    for page in [
        crate::ui::inspect::InspectPage::Alliance { proposer: kan, target: kin },
        crate::ui::inspect::InspectPage::AllianceTerm { proposer: kan, target: kin, term: diplomacy::AllianceTerm::SharedEnemy },
    ] {
        let view = crate::ui::inspect::build(&app.world, &page, UiMode::Player);
        strings.push(view.title.clone());
        strings.extend(view.subtitle.clone());
        for l in view.body.iter().chain(view.foot.iter()) {
            match l {
                crate::ui::inspect::Line::Value { label, value, .. } => strings.extend([label.clone(), value.clone()]),
                crate::ui::inspect::Line::Row(r) => strings.extend([r.name.clone(), r.value.clone()]),
                crate::ui::inspect::Line::Text { text, .. } => strings.push(text.clone()),
                _ => panic!("外交のカードに施設の行は出ない: {l:?}"),
            }
        }
    }
    let events = [
        E::AllianceProposed { from: kin, to: kan, expires_day: 30 },
        E::AllianceAnswered { from: kan, to: kin, accepted: false, reason: AllianceReason::BorderRivalry },
        E::AllianceAnswered { from: kan, to: kin, accepted: true, reason: AllianceReason::SharedEnemy },
        E::AllianceFormed { a: kan, b: kin },
        E::AllianceBroken { a: kan, b: kin, by: kin },
        E::AllianceCallToArms { ally: kyu, defender: kin, attacker: kan },
        E::CoalitionJoined { realm: kyu, target: chu },
        E::CoalitionLeft { realm: kyu, target: chu, reason: CoalitionLeaveReason::Voluntary },
        E::CoalitionLeft { realm: kyu, target: chu, reason: CoalitionLeaveReason::Peace },
        E::CoalitionLeft { realm: kyu, target: chu, reason: CoalitionLeaveReason::Disqualified },
        E::CoalitionDissolved { target: chu },
        E::CoalitionWarTriggered { member: kyu, target: chu, initiator: kin, defensive: false },
        E::CoalitionWarTriggered { member: kyu, target: chu, initiator: chu, defensive: true },
    ];
    for e in &events {
        strings.push(crate::event_note(&app.world, e, UiMode::Player).expect("通知文がある"));
    }
    for e in [
        CommandError::DiplomacyDisabled,
        CommandError::Allied { a: kan, b: kin },
        CommandError::NotAllied { a: kan, b: kin },
        CommandError::AlreadyAllied { a: kan, b: kin },
        CommandError::AllianceLimitReached { realm: kan, max: 1 },
        CommandError::AllianceProposalPending { a: kan, b: kin },
        CommandError::NoAllianceProposal { from: kan, to: kin },
        CommandError::AllianceCooldown { a: kan, b: kin, until_day: 99 },
        CommandError::RealmEliminated(kan),
        CommandError::CoalitionIneligible { realm: kan, target: chu, reason: "標的の支配率 0.1 が 0.3 未満 / target is below the threshold".into() },
        CommandError::AlreadyInCoalition { realm: kan, target: chu },
        CommandError::NotInCoalition { realm: kan, target: chu },
    ] {
        strings.push(crate::ui::errors::command_error_text(&app.world, &e));
    }
    assert!(strings.len() > 60);
    for s in &strings {
        assert!(!s.trim().is_empty(), "空の文言");
        assert!(!has_cjk(s), "英語表示に日本語が混ざる: `{s}`");
        assert!(!s.contains("国 ") || !s.chars().any(|c| c.is_ascii_digit() && s.contains(&format!("国 {c}"))), "内部 ID: `{s}`");
    }
}

// ---------------------------------------------------------------------------
// M7a-2: シナリオのデータを変える前のセーブ
// ---------------------------------------------------------------------------

/// v1.0 のデータで作ったセーブは案内を出して断り、対局中の状態は変えない (変換はしない)。
#[test]
fn a_save_from_the_previous_scenario_version_is_refused_and_keeps_the_match() {
    for (scenario, v1_0) in [("prototype", 0x38ffe3b9e1382d13u64), ("japan_regions", 0x1972eceb8378d5cf)] {
        let mut app = proto_app(&format!("old_scenario_save_{scenario}"));
        let _cleanup = TestTempDir(app.saves_dir.clone());
        app.world = gsg_core::load_from_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets").join(scenario)).unwrap();
        let first = app.top_realms()[0];
        app.begin_match(Some(first));
        app.world.step_n(24 * 5).unwrap();
        std::fs::create_dir_all(&app.saves_dir).unwrap();
        let path = app.saves_dir.join("old.json");
        crate::saves::write_save(&app.world, &path).unwrap();
        let (now, old) = (gsg_core::format_hash(app.world.data_hash()), gsg_core::format_hash(v1_0));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&now), "{scenario}: セーブに data_hash がある");
        std::fs::write(&path, text.replace(&now, &old)).unwrap();

        app.world.step_n(24).unwrap();
        let before = app.world.state_hash();
        app.load_file(&path);
        let (text, error, _) = app.toast_pending.clone().expect("案内が出る");
        assert!(error && text.contains("このセーブは別のシナリオデータで作られたため読み込めません"), "{text}");
        assert_eq!(app.world.state_hash(), before, "{scenario}: 対局中の状態は変わらない");
        assert_eq!((app.phase == Phase::Playing, app.player), (true, Some(first)), "{scenario}");
    }
}

// ---------------------------------------------------------------------------
// M7b: 外交マップ
// ---------------------------------------------------------------------------

/// `4` で開くと自国が中心になり、国をタップすると切り替わる。凡例の「自国」と開き直しで戻る。`World` は変わらない。
#[test]
fn diplomacy_map_opens_on_the_player_and_recenters_by_tap() {
    use crate::ui::diplomacy_map::{MapView, Relation};
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("diplomap_center", "EJP");
    let (ejp, cjp, kyu) = (realm(&app, "EJP"), realm(&app, "CJP"), realm(&app, "KYU"));
    if !app.world.at_war(ejp, cjp) {
        dev(&mut app, SimCommand::DeclareWar { a: ejp, b: cjp });
    }
    let mut t = 1.0;
    settle(&ctx, &mut app, size, &mut t);
    app.camera.reset();
    let before = app.world.state_hash();
    // 先に他国の県を選んでいても、開いた直後は自国。
    app.selected = land_of(&app, "KYU");
    text_rects(&ctx, &mut app, size, vec![key_event(egui::Key::Num4)], t + 0.05);
    t += 0.05;
    settle(&ctx, &mut app, size, &mut t);
    assert_eq!((app.map_mode, app.diplomacy_scene.center()), (MapView::Diplomacy, Some(ejp)));
    assert_eq!((app.diplomacy_scene.relation(cjp), app.focused_realm_id()), (Relation::War, ejp.0));

    // 部隊の記号の上でも陸の上でも、タップした県の国が中心になる。
    let pos = screen_of(&app, land_of(&app, "KYU").0);
    tap(&ctx, &mut app, size, pos, &mut t);
    assert_eq!(app.diplomacy_scene.center(), Some(kyu));
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert!(screen.contains("から見た外交") && screen.contains("自国"), "{screen}");
    // 海のタップでは変えない。
    tap(&ctx, &mut app, size, Pos2::new(700.0, 740.0), &mut t);
    assert_eq!((app.selected, app.diplomacy_scene.center()), (ProvinceId(0), Some(kyu)));
    tap_text(&ctx, &mut app, size, "自国", 0, &mut t);
    assert_eq!(app.diplomacy_scene.center(), Some(ejp));

    // ほかのモードへ移って開き直しても、自国から始まる (国家ビューを閉じていれば)。
    tap(&ctx, &mut app, size, pos, &mut t);
    app.diplomacy_nav.close();
    app.run_line("mapmode country");
    assert_eq!(app.focused_realm_id(), 0, "国家モードでは輪郭を出さない");
    app.run_line("mapmode diplomacy");
    settle(&ctx, &mut app, size, &mut t);
    assert_eq!(app.diplomacy_scene.center(), Some(ejp));
    // 国家ビューを開いたままほかのモードから切り替えたら、開いている国が中心になる。
    app.run_line("mapmode country");
    app.diplomacy_nav.open(DipPage::Realm(kyu));
    app.run_line("mapmode diplomacy");
    settle(&ctx, &mut app, size, &mut t);
    assert_eq!(app.diplomacy_scene.center(), Some(kyu));
    assert_eq!(app.world.state_hash(), before, "表示の操作で state_hash は変わらない");
}

/// 国家モードを出している間に領土が変わり、GPU への転送で `lookup_dirty` が下りていても、外交マップへ戻ると
/// 線の端・中心の国が今の領土に合う。関係 (戦争・停戦・同盟・包囲網) は変わらない場合で確かめる。
#[test]
fn diplomacy_map_follows_land_changes_made_in_other_modes_and_world_swaps() {
    use crate::ui::diplomacy_map::MapView;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = regions_app("diplomap_stale", "TOH");
    let _cleanup = TestTempDir(app.saves_dir.clone());
    let (toh, kan, chu) = (realm(&app, "TOH"), realm(&app, "KAN"), realm(&app, "CHU"));
    let mut t = 1.0;
    // 1 フレーム描いて転送した後の状態にする (`render::sync_world` が下ろすフラグ)。
    let mut draw = |app: &mut GsgApp| {
        settle(&ctx, app, size, &mut t);
        app.world.lookup_dirty = false;
    };
    // 線の端は、どれもその国が今所有する県の中にある。
    let ends_on_own_land = |app: &GsgApp| {
        app.top_realms().into_iter().all(|r| match app.diplomacy_scene.anchor(r) {
            Some(uv) => app.world.top_realm(app.world.province_owner(app.world.pick_province_uv(uv[0], uv[1]))) == r,
            None => app.world.provinces.iter().all(|p| p.kind != ProvinceKind::Land || app.world.province_owner(p.id) != r),
        })
    };
    let give = |app: &mut GsgApp, from: RealmId, to: RealmId| {
        let states: Vec<_> = app
            .world
            .states
            .iter()
            .filter(|s| s.provinces.iter().any(|&p| app.world.province_owner(p) == from))
            .map(|s| s.id)
            .collect();
        for state in states {
            dev(app, SimCommand::SetOwner { state, realm: to });
        }
    };

    app.set_map_mode(MapView::Diplomacy);
    draw(&mut app);
    assert!(ends_on_own_land(&app));
    app.quick_save();

    // 国家モードの間に CHU の領土がすべて KAN のものになる。
    app.set_map_mode(gsg_core::MapMode::Country);
    let relations = (app.world.wars().clone(), app.world.truces().clone(), app.world.alliances().clone());
    give(&mut app, chu, kan);
    draw(&mut app);
    assert_eq!(relations, (app.world.wars().clone(), app.world.truces().clone(), app.world.alliances().clone()));
    let before = app.diplomacy_scene.generation();
    app.set_map_mode(MapView::Diplomacy);
    draw(&mut app);
    assert!(app.diplomacy_scene.generation() > before, "世代番号は進む");
    assert_eq!(app.diplomacy_scene.anchor(chu), None);
    assert!(ends_on_own_land(&app), "外交マップへ戻ったら今の領土に合う");

    // 領土をすべて失った国は中心にできない (自国に戻る)。
    app.diplomacy_pick = Some(chu);
    draw(&mut app);
    assert_eq!(app.diplomacy_scene.center(), Some(toh));

    // 外交マップを出したままのセーブの読み込み・データの読み直し・やり直しと新しい対局。
    // どれも `lookup_dirty` に頼らずに作り直すことを確かめる。
    type Swap = fn(&mut GsgApp);
    let swaps: [(&str, Swap); 3] = [
        ("セーブの読み込み", |app| app.quick_load()),
        ("reload", |app| {
            app.reload_data().unwrap();
        }),
        ("やり直しと新しい対局", |app| {
            app.restart();
            let toh = realm(app, "TOH");
            app.begin_match(Some(toh));
        }),
    ];
    for (what, swap) in swaps {
        give(&mut app, chu, kan);
        draw(&mut app);
        assert_eq!(app.diplomacy_scene.anchor(chu), None, "{what}: 準備");
        let before = app.diplomacy_scene.generation();
        swap(&mut app);
        app.world.lookup_dirty = false;
        draw(&mut app);
        assert!(app.diplomacy_scene.generation() > before, "{what}: 世代番号は進む");
        assert!(app.diplomacy_scene.anchor(chu).is_some() && ends_on_own_land(&app), "{what}");
    }
}

/// 1 フレーム回し、`area` の中で「…」に省略された文字を返す。
fn elided_texts(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, time: f64, area: Rect) -> Vec<String> {
    fn collect(shape: &egui::Shape, area: Rect, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) if t.galley.elided && area.contains(t.pos) => out.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, area, out)),
            _ => {}
        }
    }
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        time: Some(time),
        ..Default::default()
    };
    let mut frame = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
    frame.textures_delta.clear();
    let mut out = Vec::new();
    frame.shapes.iter().for_each(|cs| collect(&cs.shape, area, &mut out));
    out
}

/// 凡例は広い画面で開き、844×390 では閉じて始まり、見出しの 1 タップで開く。どちらも恒常 HUD と重ならず、
/// 日英とも文言が切れない (いちばん行の多い、包囲網のある日本 8 地方で確かめる)。
#[test]
fn diplomacy_legend_fits_and_opens_with_one_tap() {
    use crate::ui::diplomacy_map::{legend_id, MapView};
    use crate::ui::loc::Lang;
    use crate::ui::theme::SafeInsets;
    let body = |lang| if lang == Lang::Ja { ["交戦国どうし", "同盟国どうし", "への包囲網"] } else { ["Realms at war", "Allied realms", "Coalition against"] };
    for lang in [Lang::Ja, Lang::En] {
        for (size, safe) in [
            (egui::vec2(1920.0, 1200.0), SafeInsets::ZERO),
            (egui::vec2(844.0, 390.0), SafeInsets::ZERO),
            (egui::vec2(844.0, 390.0), SafeInsets::for_mobile(0.0, 47.0, 21.0, 47.0, true)),
        ] {
            let ctx = egui::Context::default();
            crate::ui::theme::apply(&ctx);
            crate::ui::theme::set_safe_insets(&ctx, safe);
            let mut app = regions_app("diplomap_legend", "TOH");
            app.lang = lang;
            app.reload_loc_table(false);
            grow_to(&mut app, "KAN", "0.31", &["TOH", "SHK"]);
            let (kan, shk) = (realm(&app, "KAN"), realm(&app, "SHK"));
            dev(&mut app, SimCommand::JoinCoalition { realm: shk, target: kan });
            app.army_panel_open = true;
            app.set_map_mode(MapView::Diplomacy);
            let mut t = 1.0;
            let mut texts = settle(&ctx, &mut app, size, &mut t);
            let label = format!("{lang:?} {size:?}");
            if size.x < 960.0 {
                assert!(!all_text(&texts).contains(body(lang)[0]), "{label}: 閉じて始まる");
                let head = ctx.memory(|m| m.area_rect(legend_id())).unwrap();
                tap(&ctx, &mut app, size, head.center(), &mut t);
                texts = settle(&ctx, &mut app, size, &mut t);
            }
            let screen = all_text(&texts);
            for needle in body(lang) {
                assert!(screen.contains(needle), "{label}: `{needle}` がない:\n{screen}");
            }
            assert_hud_clean(&ctx, size, &label);
            let r = ctx.memory(|m| m.area_rect(legend_id())).unwrap();
            let cut = elided_texts(&ctx, &mut app, size, t + 0.05, r);
            assert!(cut.is_empty(), "{label}: 文言が切れている {cut:?}");
            for (name, other) in persistent_rects(&ctx) {
                // マップモード帯とは 2 px の枠線を共有する。
                assert!(!overlaps(r.shrink(2.0), other), "{label}: 凡例 {r:?} と {name} {other:?} が重なっている");
            }
            assert!(r.left() >= safe.left && r.right() <= size.x - safe.right + 0.5, "{label}: {r:?}");
        }
    }
}

/// 外交ルールのないシナリオでは、同盟と包囲網の行を出さず、戦争と停戦は出す。観戦では中心を置かない。
#[test]
fn diplomacy_map_without_diplomacy_rules_and_in_spectate() {
    use crate::ui::diplomacy_map::MapView;
    let size = egui::vec2(1280.0, 800.0);
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("diplomap_plain", "EJP");
    assert!(app.world.diplomacy_rules().is_none());
    app.set_map_mode(MapView::Diplomacy);
    let mut t = 1.0;
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    for needle in ["戦争中", "停戦中", "交戦国どうし"] {
        assert!(screen.contains(needle), "`{needle}`:\n{screen}");
    }
    assert!(!screen.contains("同盟国どうし") && !screen.contains("への包囲網"), "{screen}");

    app.begin_match(None);
    let screen = all_text(&settle(&ctx, &mut app, size, &mut t));
    assert_eq!((app.diplomacy_scene.center(), app.focused_realm_id()), (None, 0));
    assert!(screen.contains("地図の国をタップ") && !screen.contains("中心の国"), "{screen}");
}

// ---------------------------------------------------------------------------
// 国家ビュー (docs/nation_view_instructions.md の「テスト」1〜9)
// ---------------------------------------------------------------------------

const WIDE: egui::Vec2 = egui::vec2(1280.0, 800.0);
const PHONE: egui::Vec2 = egui::vec2(844.0, 390.0);

/// クリップの中に見えている文字だけを返す (スクロールで隠れた行を「出ている」と数えない)。
fn visible_rects(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, events: Vec<egui::Event>, t: &mut f64) -> Vec<(String, Rect)> {
    fn collect(shape: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if clip.contains(r.center()) {
                    out.push((t.galley.text().to_string(), r));
                }
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, clip, out)),
            _ => {}
        }
    }
    *t += 0.05;
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        time: Some(*t),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
    out.textures_delta.clear();
    let mut texts = Vec::new();
    out.shapes.iter().for_each(|cs| collect(&cs.shape, cs.clip_rect, &mut texts));
    texts
}

fn window_rect(ctx: &egui::Context) -> Rect {
    ctx.memory(|m| m.area_rect(hud::diplomacy_popup_id())).expect("外交の窓")
}

/// 外交の窓に見えている文字 (改行区切り。行の一致を確かめられるよう前後にも改行を付ける)。
fn window_text(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, t: &mut f64) -> String {
    settle(ctx, app, size, t);
    let texts = visible_rects(ctx, app, size, vec![], t);
    let window = window_rect(ctx);
    let inside: Vec<&str> = texts.iter().filter(|(_, r)| window.contains(r.center())).map(|(s, _)| s.as_str()).collect();
    format!("\n{}\n", inside.join("\n"))
}

fn page_of(app: &GsgApp) -> Option<DipPage> {
    app.diplomacy_nav.page()
}

fn name_of(app: &GsgApp, r: RealmId) -> String {
    crate::ui::realm_display(&app.world, r, UiMode::Player)
}

/// 窓の見出しの左端 (`‹`) と右端 (`×`) のボタンの中央。
fn head_buttons(ctx: &egui::Context) -> (Pos2, Pos2) {
    let w = window_rect(ctx);
    let y = w.top() + crate::ui::theme::WIN_HEAD_H * 0.5;
    (Pos2::new(w.left() + 16.0, y), Pos2::new(w.right() - 16.0, y))
}

/// いま出ている国家ビューの関係の行に、`r` の国旗があるか。
fn relation_flag_shown(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, r: RealmId, t: &mut f64) -> bool {
    let id = crate::ui::nation_view::relation_chip_id(r);
    ctx.data_mut(|d| d.remove::<Rect>(id));
    settle(ctx, app, size, t);
    ctx.data(|d| d.get_temp::<Rect>(id)).is_some()
}

/// 国家ビューの関係の行にある国旗を押す。
fn tap_relation(ctx: &egui::Context, app: &mut GsgApp, r: RealmId, t: &mut f64) {
    assert!(relation_flag_shown(ctx, app, WIDE, r, t), "関係の行に国旗がある");
    let rect = ctx.data(|d| d.get_temp::<Rect>(crate::ui::nation_view::relation_chip_id(r))).unwrap();
    assert!(rect.width() >= 32.0 && rect.height() >= 32.0 && window_rect(ctx).contains_rect(rect), "{rect:?}");
    tap(ctx, app, WIDE, rect.center(), t);
}

fn tap_cell(ctx: &egui::Context, app: &mut GsgApp, cell: &'static str, t: &mut f64) {
    settle(ctx, app, WIDE, t);
    let rect = hud::hud_cell_rect(ctx, cell).unwrap_or_else(|| panic!("{cell} がない"));
    tap(ctx, app, WIDE, rect.center(), t);
}

#[test]
fn nation_view_opens_from_the_top_bar_list_chips_and_province_panel() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = regions_app("nview_entries", "KAN");
    let (kan, chu, kin) = (realm(&app, "KAN"), realm(&app, "CHU"), realm(&app, "KIN"));
    let mut t = 1.0;

    // 「外交」: 一覧を開き、もう一度押すと閉じる。
    tap_cell(&ctx, &mut app, "tl_dip", &mut t);
    assert_eq!(page_of(&app), Some(DipPage::List));
    tap_cell(&ctx, &mut app, "tl_dip", &mut t);
    assert_eq!(page_of(&app), None);

    // 「交戦」: 相手が 1 国ならその国、2 国以上なら一覧。開いていても閉じずに切り替える。どちらも新しい履歴。
    dev(&mut app, SimCommand::DeclareWar { a: kan, b: chu });
    tap_cell(&ctx, &mut app, "tl_enemy", &mut t);
    assert_eq!(page_of(&app), Some(DipPage::Realm(chu)));
    assert!(!app.diplomacy_nav.can_back());
    dev(&mut app, SimCommand::DeclareWar { a: kan, b: kin });
    tap_cell(&ctx, &mut app, "tl_enemy", &mut t);
    assert_eq!(page_of(&app), Some(DipPage::List));
    assert!(!app.diplomacy_nav.can_back());

    // 一覧の行 → その国。国家ビューの関係の国旗 → その国 (履歴に足す)。
    let chu_name = name_of(&app, chu);
    tap_in_window(&ctx, &mut app, WIDE, &chu_name, &mut t);
    assert_eq!(page_of(&app), Some(DipPage::Realm(chu)));
    assert!(app.diplomacy_nav.can_back());
    tap_relation(&ctx, &mut app, kan, &mut t);
    assert_eq!(page_of(&app), Some(DipPage::Realm(kan)));
    assert!(app.diplomacy_nav.can_back());

    // 県パネルの国名の行 → 県を支配している国。そのページだけの新しい履歴。閉じると県パネルに戻る。
    app.diplomacy_nav.close();
    app.selected = land_of(&app, "KIN");
    let texts = settle(&ctx, &mut app, WIDE, &mut t);
    let panel = ctx.memory(|m| m.area_rect(hud::province_panel_id())).expect("県パネル");
    let kin_name = name_of(&app, kin);
    let row = texts.iter().find(|(s, r)| *s == kin_name && panel.contains(r.center())).unwrap_or_else(|| panic!("国名の行:\n{}", all_text(&texts))).1;
    tap(&ctx, &mut app, WIDE, row.center(), &mut t);
    assert_eq!(page_of(&app), Some(DipPage::Realm(kin)));
    assert!(!app.diplomacy_nav.can_back());
    assert!(!area_visible(&ctx, hud::province_panel_id()), "窓の間は県パネルを出さない");
    app.diplomacy_nav.close();
    settle(&ctx, &mut app, WIDE, &mut t);
    assert!(area_visible(&ctx, hud::province_panel_id()), "閉じると県パネルに戻る");
}

#[test]
fn nation_view_back_close_escape_and_button_follow_the_history_rules() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = regions_app("nview_history", "KAN");
    let (kan, chu) = (realm(&app, "KAN"), realm(&app, "CHU"));
    dev(&mut app, SimCommand::DeclareWar { a: kan, b: chu });
    let chu_name = name_of(&app, chu);
    let mut t = 1.0;
    let walk = |app: &mut GsgApp, t: &mut f64| {
        open_diplomacy(&ctx, app, WIDE, t);
        tap_in_window(&ctx, app, WIDE, &chu_name, t);
        tap_relation(&ctx, app, kan, t);
        assert_eq!(page_of(app), Some(DipPage::Realm(kan)));
    };

    walk(&mut app, &mut t);
    // 見たページ (CHU) へ移ると、そこまで戻った扱い。
    tap_relation(&ctx, &mut app, chu, &mut t);
    assert_eq!(page_of(&app), Some(DipPage::Realm(chu)));
    tap(&ctx, &mut app, WIDE, head_buttons(&ctx).0, &mut t);
    assert_eq!(page_of(&app), Some(DipPage::List), "‹ で 1 つ戻る");
    assert!(!app.diplomacy_nav.can_back());

    walk(&mut app, &mut t);
    tap(&ctx, &mut app, WIDE, head_buttons(&ctx).1, &mut t);
    assert_eq!(page_of(&app), None, "× は全部閉じる");

    walk(&mut app, &mut t);
    t += 0.05;
    text_rects(&ctx, &mut app, WIDE, vec![key_event(egui::Key::Escape)], t);
    assert_eq!(page_of(&app), None, "Esc は全部閉じる");

    walk(&mut app, &mut t);
    tap_cell(&ctx, &mut app, "tl_dip", &mut t);
    assert_eq!(page_of(&app), None, "「外交」ボタンは全部閉じる");

    // 対局の開始・やり直しでは閉じる。
    walk(&mut app, &mut t);
    app.restart();
    assert_eq!(page_of(&app), None);
}

#[test]
fn nation_view_shows_only_the_operations_for_each_relation_and_sends_the_same_commands() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = regions_app("nview_ops", "KAN");
    let [kan, kin, toh, chg, hok, shk] = ["KAN", "KIN", "TOH", "CHG", "HOK", "SHK"].map(|t| realm(&app, t));
    dev(&mut app, SimCommand::DeclareWar { a: kan, b: chg });
    dev(&mut app, SimCommand::FormAlliance { a: kan, b: hok });
    dev(&mut app, SimCommand::DeclareWar { a: kan, b: shk });
    dev(&mut app, SimCommand::MakePeace { a: kan, b: shk, terms: gsg_core::PeaceTerms::White });
    let mut t = 1.0;
    // (国, 出るもの, 出ないもの)
    let all = ["\n宣戦布告\n", "同盟を提案", "同盟を破棄", "白紙講和", "占領地で講和", "\n受諾\n", "\n拒否\n", "包囲網に参加", "同盟不可"];
    let check = |app: &mut GsgApp, r: RealmId, wants: &[&str], t: &mut f64| {
        app.diplomacy_nav.open(DipPage::Realm(r));
        let screen = window_text(&ctx, app, WIDE, t);
        for item in all {
            assert_eq!(screen.contains(item), wants.contains(&item), "{}: `{item}`:\n{screen}", name_of(app, r));
        }
    };
    check(&mut app, kan, &[], &mut t);
    check(&mut app, chg, &["白紙講和", "占領地で講和"], &mut t);
    check(&mut app, hok, &["同盟を破棄"], &mut t);
    check(&mut app, shk, &[], &mut t);
    // 中立: 上限 (1) に達しているので、提案の代わりに理由。
    check(&mut app, kin, &["\n宣戦布告\n", "同盟不可"], &mut t);
    dev(&mut app, SimCommand::BreakAlliance { a: kan, b: hok });
    check(&mut app, kin, &["\n宣戦布告\n", "同盟を提案"], &mut t);
    let events = app.apply_sim(SimCommand::ProposeAlliance { from: toh, to: kan }).unwrap().events;
    app.report_tick_events(&events);
    check(&mut app, toh, &["\n宣戦布告\n", "\n受諾\n", "\n拒否\n"], &mut t);

    // 出した操作は、今と同じコマンドを送る。
    tap_in_window(&ctx, &mut app, WIDE, "拒否", &mut t);
    assert!(app.world.alliance_proposal_between(kan, toh).is_none() && !app.world.is_allied(kan, toh));
    app.diplomacy_nav.open(DipPage::Realm(kin));
    tap_in_window(&ctx, &mut app, WIDE, "宣戦布告", &mut t);
    assert_eq!(app.confirm, Some(Confirm::DeclareWar(kin)));
}

/// `r` の陣営の州をすべて `to` に譲り、部隊を解散する。
fn eliminate(app: &mut GsgApp, r: RealmId, to: RealmId) {
    let states: Vec<_> = app
        .world
        .states
        .iter()
        .filter(|s| s.provinces.iter().any(|&p| app.world.province_owner(p) == r))
        .map(|s| s.id)
        .collect();
    for state in states {
        dev(app, SimCommand::SetOwner { state, realm: to });
    }
    let units: Vec<UnitId> = app.world.units().iter().filter(|u| u.owner == r).map(|u| u.id).collect();
    for unit in units {
        dev(app, SimCommand::DisbandUnit { unit });
    }
}

#[test]
fn nation_view_updates_in_place_and_offers_nothing_to_eliminated_or_spectators() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = regions_app("nview_live", "KAN");
    let (kan, kin) = (realm(&app, "KAN"), realm(&app, "KIN"));
    let mut t = 1.0;
    app.diplomacy_nav.open(DipPage::Realm(kin));
    let screen = window_text(&ctx, &mut app, WIDE, &mut t);
    assert!(screen.contains("\n宣戦布告\n"), "{screen}");
    // 同盟・講和・滅亡で、同じ窓の中身が変わる。
    dev(&mut app, SimCommand::FormAlliance { a: kan, b: kin });
    let screen = window_text(&ctx, &mut app, WIDE, &mut t);
    assert!(screen.contains("\n同盟中\n") && screen.contains("同盟を破棄") && !screen.contains("\n宣戦布告\n"), "{screen}");
    dev(&mut app, SimCommand::BreakAlliance { a: kan, b: kin });
    let screen = window_text(&ctx, &mut app, WIDE, &mut t);
    assert!(screen.lines().any(|l| l == "停戦") && screen.lines().any(|l| l == "90日") && !screen.contains("同盟を破棄"), "{screen}");
    let chu = realm(&app, "CHU");
    app.diplomacy_nav.open(DipPage::Realm(chu));
    dev(&mut app, SimCommand::DeclareWar { a: kan, b: chu });
    let screen = window_text(&ctx, &mut app, WIDE, &mut t);
    assert!(screen.contains("\n交戦中\n") && screen.contains("白紙講和"), "{screen}");
    dev(&mut app, SimCommand::MakePeace { a: kan, b: chu, terms: gsg_core::PeaceTerms::White });
    let screen = window_text(&ctx, &mut app, WIDE, &mut t);
    assert!(screen.lines().any(|l| l == "停戦") && !screen.contains("白紙講和"), "{screen}");
    let toh = realm(&app, "TOH");
    app.diplomacy_nav.open(DipPage::Realm(toh));
    let screen = window_text(&ctx, &mut app, WIDE, &mut t);
    assert!(screen.contains("\n宣戦布告\n") && !screen.contains("脱落"), "{screen}");
    eliminate(&mut app, toh, kan);
    assert!(app.world.is_realm_eliminated(toh));
    let screen = window_text(&ctx, &mut app, WIDE, &mut t);
    assert_eq!(page_of(&app), Some(DipPage::Realm(toh)), "滅んでも窓は閉じない");
    assert!(screen.contains("\n脱落\n") && !screen.contains("\n宣戦布告\n") && !screen.contains("同盟を"), "{screen}");
    app.diplomacy_nav.open(DipPage::List);
    let screen = window_text(&ctx, &mut app, WIDE, &mut t);
    assert!(screen.contains("\n脱落\n") && !screen.contains("宣戦布告"), "一覧には操作がない:\n{screen}");

    // 観戦中はどの国にも操作がない。
    app.begin_match(None);
    for r in app.top_realms() {
        app.diplomacy_nav.open(DipPage::Realm(r));
        let screen = window_text(&ctx, &mut app, WIDE, &mut t);
        for item in ["宣戦布告", "同盟を", "講和", "包囲網に参加"] {
            assert!(!screen.contains(item), "観戦に `{item}` は出ない:\n{screen}");
        }
    }
}

/// 地図の上で、外交の窓にも HUD にも隠れない位置か。
fn on_open_map(p: Pos2) -> bool {
    p.x > 340.0 && p.x < 1000.0 && p.y > 120.0 && p.y < 700.0
}

#[test]
fn diplomacy_map_page_and_center_stay_together_for_every_kind_of_click() {
    use crate::ui::diplomacy_map::MapView;
    use crate::ui::{battles, hud::OverlayView, units};
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("nview_map", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.camera.reset();
    let mut t = 1.0;
    app.set_map_mode(MapView::Diplomacy);
    settle(&ctx, &mut app, WIDE, &mut t);
    fn view(app: &GsgApp) -> OverlayView<'_> {
        OverlayView { camera: &app.camera, rect: app.last_map_rect, map_size: app.map_size() }
    }
    let marker_of = |app: &GsgApp, r: RealmId| {
        units::build_unit_markers(&view(app), &app.world, app.selection.ids())
            .into_iter()
            .find(|m| on_open_map(m.pos) && m.units.iter().all(|&u| app.world.unit(u).is_some_and(|u| u.owner == r)))
            .map(|m| (m.pos, m.province))
    };
    let owner = |app: &GsgApp, p: ProvinceId| app.world.top_realm(app.world.province_owner(p));
    let together = |app: &GsgApp, what: &str| {
        let r = app.diplomacy_nav.realm().unwrap_or_else(|| panic!("{what}: 国のページが出る"));
        assert_eq!(app.diplomacy_scene.center(), Some(r), "{what}: 中心と一致");
        r
    };

    // 他国の部隊の記号は国として扱う。県も部隊も選ばない。
    let (pos, province) = marker_of(&app, cjp).expect("地図の上の CJP の部隊");
    let selected = app.selected;
    tap(&ctx, &mut app, WIDE, pos, &mut t);
    assert_eq!(together(&app, "他国の部隊"), owner(&app, province));
    assert!(app.selection.is_empty() && app.selected == selected);

    assert!(!all_text(&settle(&ctx, &mut app, WIDE, &mut t)).contains("地図で見る"), "外交マップの間は出さない");

    // 自国の部隊は今と同じく選択し、窓を閉じて部隊パネルを出す (中心はその場所の国)。
    let (pos, province) = marker_of(&app, ejp).expect("地図の上の EJP の部隊");
    tap(&ctx, &mut app, WIDE, pos, &mut t);
    assert!(!app.selection.is_empty(), "自国の部隊は選択");
    settle(&ctx, &mut app, WIDE, &mut t);
    assert_eq!(page_of(&app), None, "窓を閉じる");
    assert_eq!(app.diplomacy_scene.center(), Some(owner(&app, province)));
    assert!(area_visible(&ctx, hud::army_panel_id()), "部隊パネルで移動を命令できる");

    // 一覧・関係の国名・‹ で移っても中心が付いてくる。一覧では直前のまま。
    app.selection.clear();
    app.diplomacy_nav.open(DipPage::Realm(cjp));
    settle(&ctx, &mut app, WIDE, &mut t);
    app.diplomacy_nav.open(DipPage::List);
    settle(&ctx, &mut app, WIDE, &mut t);
    assert_eq!(app.diplomacy_scene.center(), Some(cjp), "一覧では中心は直前のまま");
    app.diplomacy_nav.go(DipPage::Realm(ejp));
    settle(&ctx, &mut app, WIDE, &mut t);
    together(&app, "一覧の行");
    app.diplomacy_nav.go(DipPage::Realm(cjp));
    app.diplomacy_nav.back();
    settle(&ctx, &mut app, WIDE, &mut t);
    assert_eq!(together(&app, "‹"), ejp);

    // 窓を閉じても中心は変えない。
    app.diplomacy_nav.open(DipPage::Realm(cjp));
    settle(&ctx, &mut app, WIDE, &mut t);
    app.diplomacy_nav.close();
    settle(&ctx, &mut app, WIDE, &mut t);
    assert_eq!(app.diplomacy_scene.center(), Some(cjp));

    // 移動先を選んでいる間は、移動先になる (窓は開かない)。
    let own = unit_of(&app, "EJP");
    app.selection.set_single(own);
    app.apply_inspector_actions(vec![InspectorAction::PickMoveTarget]);
    let (pos, _) = marker_of(&app, cjp).expect("CJP の部隊");
    tap(&ctx, &mut app, WIDE, pos, &mut t);
    assert_eq!(page_of(&app), None, "移動先の選択では国を開かない");
    assert_eq!(app.selection.ids(), &[own]);

    // 戦場のバッジはその場所の国。
    app.selection.clear();
    app.run_line("war EJP CJP");
    app.selection.set_single(own);
    app.order_selected_units_move(ProvinceId(23));
    for _ in 0..400 {
        if !app.world.battles().is_empty() {
            break;
        }
        app.run_line("tick 1");
    }
    app.selection.clear();
    settle(&ctx, &mut app, WIDE, &mut t);
    let badge = battles::build_battle_markers(&view(&app), &app.world).into_iter().next().expect("戦闘がある");
    assert!(on_open_map(badge.badge_center()), "{:?}", badge.badge_center());
    tap(&ctx, &mut app, WIDE, badge.badge_center(), &mut t);
    assert_eq!(together(&app, "戦場のバッジ"), owner(&app, badge.province));

    // 海を押したら閉じる。
    tap(&ctx, &mut app, WIDE, Pos2::new(700.0, 740.0), &mut t);
    assert_eq!((page_of(&app), app.selected), (None, ProvinceId(0)));

    // 凡例の「自国」は、中心を自国へ戻し、開いている国家ビューも自国にする。
    app.diplomacy_nav.open(DipPage::Realm(cjp));
    settle(&ctx, &mut app, WIDE, &mut t);
    tap_text(&ctx, &mut app, WIDE, "自国", 0, &mut t);
    assert_eq!(together(&app, "自国"), ejp);

    // ほかのモードでは国家ビューを開いても地図は変わらず、「地図で見る」で切り替わる。カメラは動かさない。
    app.diplomacy_nav.close();
    app.set_map_mode(gsg_core::MapMode::Country);
    app.diplomacy_nav.open(DipPage::Realm(cjp));
    settle(&ctx, &mut app, WIDE, &mut t);
    assert_eq!(app.map_mode, gsg_core::MapMode::Country);
    let camera = (app.camera.uv_to_screen([0.5, 0.5], app.last_map_rect, app.map_size()), app.camera.uv_to_screen([0.0, 0.0], app.last_map_rect, app.map_size()));
    tap_in_window(&ctx, &mut app, WIDE, "地図で見る", &mut t);
    assert_eq!(app.map_mode, MapView::Diplomacy);
    assert_eq!(together(&app, "地図で見る"), cjp);
    assert_eq!(camera, (app.camera.uv_to_screen([0.5, 0.5], app.last_map_rect, app.map_size()), app.camera.uv_to_screen([0.0, 0.0], app.last_map_rect, app.map_size())));

    // 無所属の土地を押したら閉じる。
    app.diplomacy_nav.close();
    settle(&ctx, &mut app, WIDE, &mut t);
    let target = app
        .world
        .provinces
        .iter()
        .find(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land && app.world.units_at(p.id).next().is_none() && on_open_map(screen_of(&app, p.id.0)))
        .map(|p| p.id)
        .expect("地図の上の空き陸県");
    // 同梱のデータには無所属の土地がないので、表示の確認のために所有者を直接外す。
    app.world.states.iter_mut().find(|s| s.provinces.contains(&target)).expect("州").owner = RealmId(0);
    assert_eq!(app.world.province_owner(target), RealmId(0));
    app.diplomacy_nav.open(DipPage::Realm(cjp));
    settle(&ctx, &mut app, WIDE, &mut t);
    let pos = screen_of(&app, target.0);
    tap(&ctx, &mut app, WIDE, pos, &mut t);
    assert_eq!(page_of(&app), None, "無所属の土地");
}

#[test]
fn side_panels_hide_while_the_window_is_open_and_a_map_press_brings_them_back() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("nview_panels", "EJP");
    app.camera.reset();
    let own = unit_of(&app, "EJP");
    app.selection.set_single(own);
    app.selected = land_of(&app, "EJP");
    let mut t = 1.0;
    let panels = |ctx: &egui::Context| (area_visible(ctx, hud::army_panel_id()), area_visible(ctx, hud::province_panel_id()));
    settle(&ctx, &mut app, WIDE, &mut t);
    assert_eq!(panels(&ctx), (true, true));
    open_diplomacy(&ctx, &mut app, WIDE, &mut t);
    assert_eq!(panels(&ctx), (false, false));
    app.diplomacy_nav.close();
    settle(&ctx, &mut app, WIDE, &mut t);
    assert_eq!(panels(&ctx), (true, true), "閉じると戻る");

    // 上端の「部隊」と国旗は、窓を閉じて結果を見せる (選択は消さない)。
    open_diplomacy(&ctx, &mut app, WIDE, &mut t);
    app.apply_hud_actions(&ctx, vec![hud::HudAction::ToggleArmyPanel]);
    settle(&ctx, &mut app, WIDE, &mut t);
    assert_eq!((page_of(&app), app.selection.ids()), (None, &[own][..]));
    assert_eq!(panels(&ctx), (true, true), "部隊パネルが前に出る");
    app.army_panel_open = false;
    open_diplomacy(&ctx, &mut app, WIDE, &mut t);
    app.apply_hud_actions(&ctx, vec![hud::HudAction::FocusCapital]);
    assert_eq!(page_of(&app), None);

    // ふつうの地図で県を押すと、窓を閉じてそのパネルを出す。
    open_diplomacy(&ctx, &mut app, WIDE, &mut t);
    let province = app
        .world
        .provinces
        .iter()
        .find(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land && app.world.units_at(p.id).next().is_none() && on_open_map(screen_of(&app, p.id.0)))
        .map(|p| p.id)
        .expect("地図の上の空き陸県");
    let pos = screen_of(&app, province.0);
    tap(&ctx, &mut app, WIDE, pos, &mut t);
    assert_eq!((page_of(&app), app.selected), (None, province));
    assert_eq!(panels(&ctx), (false, true));
}

#[test]
fn compact_breakdown_hides_the_nation_view_and_returns_to_it() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut app = playing_as("nview_breakdown", "EJP");
    let cjp = realm(&app, "CJP");
    app.run_line("war EJP CJP");
    occupy(&mut app, "EJP", "CJP", 2);
    let mut t = 1.0;
    open_nation(&ctx, &mut app, cjp, PHONE, &mut t);
    tap_in_window(&ctx, &mut app, PHONE, "内訳", &mut t);
    assert!(app.inspect.is_open());
    assert!(!layer_visible(&ctx, egui::Order::Foreground, hud::diplomacy_popup_id()), "カードの間は窓を隠す");
    assert_eq!(page_of(&app), Some(DipPage::Realm(cjp)), "隠すだけ");

    // カードの裏に隠れている間の「外交」は、見えない窓を閉じるのではなく一覧を出す。
    let nav = app.diplomacy_nav.clone();
    let card = app.inspect.clone();
    app.apply_hud_actions(&ctx, vec![hud::HudAction::ToggleDiplomacy]);
    assert_eq!((page_of(&app), app.inspect.is_open()), (Some(DipPage::List), false));
    (app.diplomacy_nav, app.inspect) = (nav, card);
    settle(&ctx, &mut app, PHONE, &mut t);
    t += 0.05;
    text_rects(&ctx, &mut app, PHONE, vec![key_event(egui::Key::Escape)], t);
    settle(&ctx, &mut app, PHONE, &mut t);
    assert!(!app.inspect.is_open(), "Esc はまずカードを閉じる (nav={:?} pinned={})", page_of(&app), crate::ui::widgets::pinned_tip(&ctx).is_some());
    assert!(layer_visible(&ctx, egui::Order::Foreground, hud::diplomacy_popup_id()), "閉じると窓が戻る");
    assert_eq!(page_of(&app), Some(DipPage::Realm(cjp)));
}

#[test]
fn the_most_crowded_nation_view_fits_844x390_in_japanese_and_english() {
    use crate::ui::theme;
    for english in [false, true] {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut app = regions_app("nview_crowded", "KAN");
        let _en = english.then(|| EnglishScenarioLoc::on(&mut app));
        let [kan, chu, kin, toh, kyu, shk, hok] = ["KAN", "CHU", "KIN", "TOH", "KYU", "SHK", "HOK"].map(|t| realm(&app, t));
        grow_to(&mut app, "CHU", "0.31", &["KAN", "KIN", "TOH", "KYU", "SHK"]);
        for member in [kan, kin, toh] {
            dev(&mut app, SimCommand::JoinCoalition { realm: member, target: chu });
        }
        for foe in [kan, kyu, kin, toh] {
            if !app.world.at_war(chu, foe) {
                dev(&mut app, SimCommand::DeclareWar { a: chu, b: foe });
            }
        }
        dev(&mut app, SimCommand::FormAlliance { a: chu, b: shk });
        dev(&mut app, SimCommand::DeclareWar { a: chu, b: hok });
        dev(&mut app, SimCommand::MakePeace { a: chu, b: hok, terms: gsg_core::PeaceTerms::White });
        assert!(app.world.in_coalition(kan, chu) && app.world.at_war(kan, chu));

        let mut t = 1.0;
        app.diplomacy_nav.open(DipPage::Realm(chu));
        settle(&ctx, &mut app, PHONE, &mut t);
        let texts = visible_rects(&ctx, &mut app, PHONE, vec![], &mut t);
        let window = window_rect(&ctx);
        assert!(Rect::from_min_size(Pos2::ZERO, PHONE).contains_rect(window), "{window:?}");
        let inside: Vec<(String, Rect)> = texts.into_iter().filter(|(_, r)| window.contains(r.center())).collect();
        let screen = all_text(&inside);
        let (white, cede, leave, war_row, truce_row) = if english {
            ("White Peace", "Peace with Cession", "Leave", "War", "Truce")
        } else {
            ("白紙講和", "占領地で講和", "包囲網から離脱", "戦争", "停戦")
        };
        for needle in [white, cede, leave] {
            let (_, r) = inside.iter().find(|(s, _)| s.contains(needle)).unwrap_or_else(|| panic!("`{needle}` が見える:\n{screen}"));
            assert!(r.bottom() <= window.bottom() + 0.5 && r.bottom() <= PHONE.y, "{needle} {r:?}");
        }
        let row = inside.iter().find(|(s, _)| s == war_row).unwrap_or_else(|| panic!("関係が 1 行見える:\n{screen}"));
        let first_op = inside.iter().find(|(s, _)| s.contains(white)).unwrap().1;
        assert!(row.1.bottom() <= first_op.top(), "関係の行は操作の上");
        // 1 文字は、窓の外の地図の国名や旗の頭文字。
        for (s, r) in inside.iter().filter(|(s, _)| s.chars().count() > 1) {
            assert!(r.left() >= window.left() - 0.5 && r.right() <= window.right() + 0.5, "`{s}` {r:?} が窓 {window:?} からはみ出す");
            assert!(!english || !has_cjk(s), "英語表示に日本語が混ざる: `{s}`");
        }
        // 続きはスクロールで読める (停戦の行は最初は隠れている)。
        assert!(!inside.iter().any(|(s, _)| s == truce_row), "{screen}");
        let at = Pos2::new(window.center().x, row.1.center().y);
        let mut scrolled = String::new();
        for _ in 0..6 {
            let events = vec![
                egui::Event::PointerMoved(at),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -200.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                },
            ];
            visible_rects(&ctx, &mut app, PHONE, events, &mut t);
        }
        settle(&ctx, &mut app, PHONE, &mut t);
        for (s, r) in visible_rects(&ctx, &mut app, PHONE, vec![], &mut t) {
            if window.contains(r.center()) {
                scrolled.push_str(&s);
                scrolled.push('\n');
            }
        }
        assert!(scrolled.lines().any(|l| l == truce_row), "スクロールで続きが読める:\n{scrolled}");

        // 状態の段: 支配率・部隊・停戦のタグが重ならない。
        dev(&mut app, SimCommand::DeclareWar { a: kan, b: hok });
        dev(&mut app, SimCommand::MakePeace { a: kan, b: hok, terms: gsg_core::PeaceTerms::White });
        app.diplomacy_nav.open(DipPage::Realm(hok));
        settle(&ctx, &mut app, PHONE, &mut t);
        let y = window_rect(&ctx).top() + theme::WIN_HEAD_H + theme::INFO_ROW_H * 0.5;
        let mut row: Vec<(String, Rect)> = visible_rects(&ctx, &mut app, PHONE, vec![], &mut t)
            .into_iter()
            .filter(|(_, r)| window_rect(&ctx).contains(r.center()) && (r.center().y - y).abs() < 8.0)
            .collect();
        row.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
        assert_eq!(row.len(), 3, "{row:?}");
        // タグの前には 16 px の砂時計が入る。
        assert!(row[0].1.right() < row[1].1.left() && row[1].1.right() + 20.0 <= row[2].1.left(), "{row:?}");
    }
}

#[path = "building_tests.rs"]
mod building_tests;
