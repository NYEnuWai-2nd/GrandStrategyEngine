//! M4a Step 5: プレイヤー向け GUI の流れ (国選択・操作範囲・編成 / 宣戦・セーブ / ロード・終局) のテスト。
//!
//! 実際のアプリと同じ `update_frame` を回し、World は `SimCommand` 経由でしか変わらないことも確かめる。
use std::path::{Path, PathBuf};

use eframe::egui;
use gsg_core::{ProvinceId, ProvinceKind, RealmId, SimCommand, UnitId};

use crate::session::{Confirm, EndScreen, Phase};
use crate::tests::{click_at, frame_text, japan_app, key, make_test_app, run_frame, screen_of};
use crate::ui::hud::{self, InspectorAction, InspectorTab, ProvinceAction};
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
    app.selected_unit = Some(enemy);
    let target = land_of(&app, "CJP");
    app.order_selected_unit_move(target);
    assert_eq!(app.world.state_hash(), hash);
    assert!(app.last_notice().is_some_and(|n| n.error && n.text.contains("他国")));
    app.apply_inspector_actions(vec![InspectorAction::PickMoveTarget]);
    assert!(!app.move_pick, "他国ユニットでは移動先の選択に入れない");
    app.apply_inspector_actions(vec![InspectorAction::StopUnit(enemy)]);
    assert_eq!(app.world.state_hash(), hash);

    // 自陣営のユニットなら選択モードに入れる。
    app.selected_unit = Some(own);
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
    app.selected_unit = Some(enemy);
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
    app.selected_unit = Some(own);
    app.apply_inspector_actions(vec![InspectorAction::PickMoveTarget]);
    assert!(app.move_pick);

    run_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
    assert!(!app.move_pick, "Esc で移動先の選択をやめる");
    assert_eq!(app.selected_unit, Some(own), "最初の Esc ではユニット選択は外れない");

    app.apply_inspector_actions(vec![InspectorAction::PickMoveTarget]);
    let pos = screen_of(&app, to.0);
    click_at(&ctx, &mut app, pos, egui::PointerButton::Primary);
    assert!(!app.move_pick);
    let movement = app.world.unit(own).unwrap().movement.clone();
    assert!(movement.is_some_and(|m| m.path.last() == Some(&to)), "左クリックした県へ MoveUnit が送られる");
}

#[test]
fn province_action_appears_only_in_the_right_context() {
    let app = playing_as("context", "EJP");
    let ejp = realm(&app, "EJP");
    let (own, foe, other) = (land_of(&app, "EJP"), land_of(&app, "CJP"), land_of(&app, "WJP"));
    let w = &app.world;
    match hud::province_action(w, Some(ejp), own) {
        ProvinceAction::Recruit { owner, cost, blocked } => {
            assert_eq!(owner, ejp);
            assert_eq!(cost, w.scenario().rules.recruit_cost());
            assert!(blocked.is_none());
        }
        other => panic!("自領には編成: {other:?}"),
    }
    assert!(matches!(hud::province_action(w, Some(ejp), foe), ProvinceAction::DeclareWar { target } if target == realm(&app, "CJP")));
    assert!(matches!(hud::province_action(w, Some(ejp), other), ProvinceAction::DeclareWar { .. }));
    // 操作する陣営が無い (観戦・国選択前) ときは何も出さない。
    assert_eq!(hud::province_action(w, None, own), ProvinceAction::None);
    // 海・無効な県は対象外。
    assert_eq!(hud::province_action(w, Some(ejp), ProvinceId(0)), ProvinceAction::None);
    if let Some(sea) = w.provinces.iter().find(|p| p.id.0 != 0 && p.kind != ProvinceKind::Land) {
        assert_eq!(hud::province_action(w, Some(ejp), sea.id), ProvinceAction::None);
    }
    // 交戦中なら宣戦ではなく「交戦中」。
    let mut at_war = playing_as("context_war", "EJP");
    at_war.world.apply_command(SimCommand::DeclareWar { a: ejp, b: realm(&at_war, "CJP") }).unwrap();
    let foe = land_of(&at_war, "CJP");
    assert!(matches!(hud::province_action(&at_war.world, Some(ejp), foe), ProvinceAction::AtWar { with } if with == realm(&at_war, "CJP")));
}

#[test]
fn recruit_button_is_shown_on_own_land_and_issues_recruit_unit() {
    let ctx = egui::Context::default();
    let mut app = playing_as("recruit", "EJP");
    let ejp = realm(&app, "EJP");
    let province = land_of(&app, "EJP");
    app.selected = province;
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(text.contains("部隊編成（コスト 60.0）"), "自領に編成ボタン:\n{text}");
    assert!(!text.contains("宣戦布告"), "{text}");

    let units_before = app.world.units().len();
    let stock_before = app.world.stockpile(ejp);
    app.apply_inspector_actions(vec![InspectorAction::Recruit { owner: ejp, province }]);
    assert_eq!(app.world.units().len(), units_before + 1);
    assert_eq!(stock_before - app.world.stockpile(ejp), app.world.scenario().rules.recruit_cost());

    // 物資が足りなくなったらボタンは消え、理由が 1 行出る (無効ボタンは出さない)。
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(!text.contains("部隊編成（コスト"), "足りないときにボタンは出さない:\n{text}");
    assert!(text.contains("物資が足りません"), "理由が出る:\n{text}");
    // それでも命令が来たら (古い画面からの操作など) エンジンが拒否し、通知する。
    let hash = app.world.state_hash();
    app.apply_inspector_actions(vec![InspectorAction::Recruit { owner: ejp, province }]);
    assert_eq!(app.world.state_hash(), hash);
    assert!(app.last_notice().is_some_and(|n| n.error));
}

#[test]
fn declare_war_needs_confirmation_and_there_is_no_peace_button() {
    let ctx = egui::Context::default();
    let mut app = playing_as("declare", "EJP");
    let (ejp, cjp) = (realm(&app, "EJP"), realm(&app, "CJP"));
    app.selected = land_of(&app, "CJP");
    run_frame(&ctx, &mut app, vec![]);
    let text = frame_text(&ctx, &mut app, vec![]);
    assert!(text.contains("宣戦布告"), "他陣営の領土に宣戦布告ボタン:\n{text}");
    assert!(!text.contains("部隊編成"), "{text}");

    // ボタンは確認を出すだけ。World はまだ変わらない。
    let hash = app.world.state_hash();
    app.apply_inspector_actions(vec![InspectorAction::DeclareWar(cjp)]);
    assert_eq!(app.confirm, Some(Confirm::DeclareWar(cjp)));
    assert_eq!(app.world.state_hash(), hash);
    run_frame(&ctx, &mut app, vec![]); // 新しいウィンドウは 1 フレーム目はサイズ測定だけ
    let dialog = frame_text(&ctx, &mut app, vec![]);
    assert!(dialog.contains("講和できません"), "全面戦争の注意:\n{dialog}");
    // 確認中は Esc で取り消せる。
    run_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
    assert_eq!(app.confirm, None);
    assert!(!app.world.at_war(ejp, cjp));

    // 「はい」で DeclareWar が送られる。以後は「交戦中」の表示で、講和の操作はどこにもない。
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
}

#[test]
fn f5_f9_roundtrip_restores_the_saved_state_and_pauses() {
    let ctx = egui::Context::default();
    let mut app = playing_as("quicksave", "EJP");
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
    let _ = std::fs::remove_dir_all(&app.saves_dir);
}

#[test]
fn failed_load_reports_the_reason_and_keeps_the_current_state() {
    let ctx = egui::Context::default();
    let mut app = playing_as("badload", "EJP");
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
    let _ = std::fs::remove_dir_all(&app.saves_dir);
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
    assert!(text.contains("勝利"), "勝利の表示:\n{text}");
    assert!(text.contains("経過日数"), "{text}");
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
    app.end_screen = EndScreen::Dismissed;
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::Dismissed);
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
    let ejp = realm(&app, "EJP");
    let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
    for state in states {
        app.world.apply_command(SimCommand::SetOwner { state, realm: ejp }).unwrap();
    }
    app.run_line("tick 24");
    run_frame(&ctx, &mut app, vec![]);
    assert_eq!(app.end_screen, EndScreen::Shown);
    app.end_screen = EndScreen::Dismissed;
    app.quick_save();
    app.end_screen = EndScreen::None;
    app.quick_load();
    assert_eq!(app.end_screen, EndScreen::Dismissed);
    let _ = std::fs::remove_dir_all(&app.saves_dir);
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
    app.selected = own;
    app.inspector_tab = InspectorTab::Unit;
    app.selected_unit = Some(unit_of(&app, "EJP"));
    run_frame(&ctx, &mut app, vec![]);
    app.apply_inspector_actions(vec![InspectorAction::SetTab(InspectorTab::Province), InspectorAction::PickMoveTarget, InspectorAction::CancelMovePick]);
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

    // 対局中 (自領・他領のインスペクタ、メニュー、確認、ログ履歴)。
    app.begin_match(Some(realm(&app, "EJP")));
    app.selected_unit = Some(unit_of(&app, "EJP"));
    for tab in [InspectorTab::Province, InspectorTab::Unit] {
        for province in [land_of(&app, "EJP"), land_of(&app, "CJP")] {
            app.selected = province;
            app.inspector_tab = tab;
            run_frame(&ctx, &mut app, vec![]);
            check("インスペクタ", &frame_text(&ctx, &mut app, vec![]));
        }
    }
    app.menu_open = true;
    app.log_open = true;
    app.refresh_saves();
    run_frame(&ctx, &mut app, vec![]);
    let menu = frame_text(&ctx, &mut app, vec![]);
    check("メニュー", &menu);
    assert!(menu.contains("クイックセーブ") && menu.contains("最初からやり直す") && menu.contains("開発者モード"), "{menu}");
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
    assert!(end.contains("勝利"), "{end}");
    check("終局画面", &end);
    assert!(!app.console.open, "プレイヤーモードにコンソールはない");
}

#[test]
fn relevant_notices_outrank_newer_minor_ones_for_a_few_days() {
    let mut app = playing_as("notices", "EJP");
    app.notify("自軍の部隊を編成しました", false);
    app.push_notice("西日本連合が高知県で部隊を編成しました", false, true);
    assert_eq!(app.strip_notice().unwrap().text, "自軍の部隊を編成しました", "関係する通知を優先して出す");
    assert_eq!(app.last_notice().unwrap().text, "西日本連合が高知県で部隊を編成しました", "履歴には新しい順に残る");

    // 日数が経って関係ある通知が古くなったら、新しい方を出す。
    app.run_line("tick 96");
    app.push_notice("西日本連合が高知県で部隊を編成しました", false, true);
    assert!(app.strip_notice().unwrap().minor);

    // 新しい関係のある通知は常に最優先。
    app.notify("宣戦布告しました", true);
    assert_eq!(app.strip_notice().unwrap().text, "宣戦布告しました");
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
