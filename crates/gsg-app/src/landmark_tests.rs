//! M5a Step 2: 要所のマーカー・内訳カード・首都陥落のトーストの流れのテスト。
//!
//! `flow_tests` の子モジュール (非公開の補助関数をそのまま使う)。試作シナリオを一時フォルダへ写し、
//! そこへ州タグ・修正値・`on_actions` を足した試験用のシナリオを使う (データは `assets/` を書き換えない)。
use std::path::Path;

use super::*;
use crate::tests::TestTempDir;
use crate::ui::breakdown::{self, BreakdownState, BreakdownTarget};
use crate::ui::hud::OverlayView;
use crate::ui::landmarks;
use crate::ui::theme;
use gsg_core::{Fixed, ModifierKind, ResourceId, WorldEvent};

const MODIFIERS: &str = r#"{
  "modifiers": [
    { "id": "capital", "effects": [ { "target": "resource_income", "add": 3 } ] },
    { "id": "metropolis", "effects": [ { "target": "resource_income", "mult": 0.5 } ] },
    { "id": "capital_lost", "effects": [
        { "target": "unit_attack", "mult": -0.5 }, { "target": "unit_defense", "mult": -0.5 } ] },
    { "id": "drill", "effects": [ { "target": "recruit_cost", "mult": -0.5 } ] }
  ],
  "province_tags": { "capital": ["capital"], "metropolis": ["metropolis"] }
}"#;

/// 首都陥落 → 90 日の戦闘力低下 → 奪還で解除。開始時にはどの陣営にも `drill` (編成費半減) が付く。
const ON_ACTIONS: &str = r#"{
  "on_startup": [ { "effect": "add_modifier", "id": "drill" } ],
  "on_province_controller_changed": [
    { "effect": "if",
      "limit": "province.tag.capital and province.owner == realm and province.controller != realm",
      "then": [ { "effect": "add_modifier", "id": "capital_lost", "days": 90 } ] },
    { "effect": "if",
      "limit": "province.tag.capital and province.owner == realm and province.controller == realm",
      "then": [ { "effect": "remove_modifier", "id": "capital_lost" } ] }
  ] }"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Data {
    /// 州タグも修正値も無い (M4 までと同じ)。
    Plain,
    /// 東日本の首都・大都市・タグだけの港、中日本の首都に州タグがあり、修正値と `on_actions` がある。
    Tagged,
}

struct Fx {
    app: GsgApp,
    _dir: TestTempDir,
    /// 東日本 (プレイヤー) の首都・大都市・「港」(対応する絵のないタグ)。
    cap: ProvinceId,
    metro: ProvinceId,
    port: ProvinceId,
    /// 中日本の首都。
    cjp_cap: ProvinceId,
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn json(path: &Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn write_json(path: &Path, v: &serde_json::Value) {
    std::fs::write(path, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

fn fixture(name: &str, data: Data) -> Fx {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype");
    // 試作シナリオから、東日本・中日本の陸地を ID 順に拾う (県の ID をテストに決め打ちしない)。
    let base = gsg_core::load_from_dir(&src).expect("assets/prototype を読み込めること");
    let lands = |tag: &str| -> Vec<ProvinceId> {
        let r = base.realm_by_tag(tag).unwrap();
        let mut v: Vec<ProvinceId> = base
            .provinces
            .iter()
            .filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land && p.controller == Some(r))
            .map(|p| p.id)
            .collect();
        v.sort();
        v
    };
    let (ejp, cjp) = (lands("EJP"), lands("CJP"));
    // 中日本の首都は、東日本が攻めても奪われやすいよう、ただ ID が最小の県にしておく。
    let (cap, metro, port, cjp_cap) = (ejp[0], ejp[1], ejp[2], cjp[0]);

    let dir = TestTempDir::new(&format!("gsg_landmark_{name}"));
    copy_dir(&src.join("data"), &dir.join("data"));
    copy_dir(&src.join("map"), &dir.join("map"));
    let provinces_path = dir.join("data/provinces.json");
    let mut provinces = json(&provinces_path);
    let list = if provinces.is_array() { &mut provinces } else { &mut provinces["provinces"] };
    for p in list.as_array_mut().unwrap() {
        let id = p["id"].as_u64().unwrap() as u16;
        p.as_object_mut().unwrap().remove("tags");
        if data == Data::Tagged {
            let tags: Vec<&str> = match id {
                i if i == cap.0 || i == cjp_cap.0 => vec!["capital"],
                i if i == metro.0 => vec!["metropolis"],
                i if i == port.0 => vec!["port"],
                _ => continue,
            };
            p["tags"] = serde_json::json!(tags);
        }
    }
    write_json(&provinces_path, &provinces);
    if data == Data::Plain {
        // AI の県タグ重みは州タグが無いと不正になるので、州タグの無いシナリオでは付けない。
        let scenario_path = dir.join("data/scenario.json");
        let mut scenario = json(&scenario_path);
        scenario.as_object_mut().unwrap().remove("ai_profiles");
        // M5a Step 4: 首都のタグ (`rules.capital_tag`) も州タグが無いと不正になる。
        scenario["rules"].as_object_mut().unwrap().remove("capital_tag");
        write_json(&scenario_path, &scenario);
    }
    let events_path = dir.join("data/events.json");
    let mut events = json(&events_path);
    events.as_object_mut().unwrap().remove("on_actions");
    let _ = std::fs::remove_file(dir.join("data/modifiers.json"));
    if data == Data::Tagged {
        std::fs::write(dir.join("data/modifiers.json"), MODIFIERS).unwrap();
        events["on_actions"] = serde_json::from_str(ON_ACTIONS).unwrap();
    }
    write_json(&events_path, &events);

    let mut app = crate::tests::make_test_app();
    app.world = gsg_core::load_from_dir(&dir).unwrap_or_else(|e| panic!("{e}"));
    app.assets_dir = Some(dir.0.clone());
    app.phase = Phase::NationSelect;
    app.saves_dir = fresh_dir(name);
    let player = realm(&app, "EJP");
    app.begin_match(Some(player));
    Fx { app, _dir: dir, cap, metro, port, cjp_cap }
}

// ---- 画面の操作の補助 ----

fn frame_sized(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, events: Vec<egui::Event>, time: f64) -> Vec<(String, Rect)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()))),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    let mut all = vec![egui::Event::ModifiersChanged(NONE)];
    all.extend(events);
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events: all,
        time: Some(time),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, std::time::Instant::now()));
    out.textures_delta.clear();
    let mut texts = Vec::new();
    out.shapes.iter().for_each(|cs| collect(&cs.shape, &mut texts));
    texts
}

/// 1 フレームの描画の中で `needle` を含む最初の文字列の中心 (ツールチップ・ホバーに頼らず位置を知る)。
fn find_text(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, needle: &str, t: &mut f64) -> Pos2 {
    *t += 0.05;
    let texts = frame_sized(ctx, app, size, vec![], *t);
    texts
        .iter()
        .find(|(s, _)| s.contains(needle))
        .map(|(_, r)| r.center())
        .unwrap_or_else(|| panic!("`{needle}` の文字が画面にない:\n{}", texts.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>().join(" | ")))
}

/// 指 1 本のタップ (押して 0.1 秒で離す。ホバーの前振りは無い: 押下と同じフレームでポインタが現れる)。
fn tap(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, pos: Pos2, t: &mut f64) {
    *t += 0.05;
    frame_sized(ctx, app, size, vec![egui::Event::PointerMoved(pos), button(pos, true, NONE)], *t);
    *t += 0.05;
    frame_sized(ctx, app, size, vec![], *t);
    *t += 0.05;
    frame_sized(ctx, app, size, vec![], *t);
    *t += 0.01;
    frame_sized(ctx, app, size, vec![button(pos, false, NONE)], *t);
    *t += 0.05;
    frame_sized(ctx, app, size, vec![], *t);
    *t += 0.05;
    frame_sized(ctx, app, size, vec![], *t);
}

const DESKTOP: egui::Vec2 = egui::vec2(1280.0, 800.0);
const COMPACT: egui::Vec2 = egui::vec2(844.0, 390.0);

fn card_visible(ctx: &egui::Context) -> bool {
    layer_visible(ctx, egui::Order::Foreground, breakdown::card_id())
}

fn card_rect(ctx: &egui::Context) -> Rect {
    ctx.memory(|m| m.area_rect(breakdown::card_id())).expect("内訳カードがある")
}

fn fall_of(app: &mut GsgApp, province: ProvinceId, to: &str) -> Vec<WorldEvent> {
    let to = realm(app, to);
    let events = app.apply_sim(SimCommand::SetController { province, realm: to }).expect("支配を移せる").events;
    app.report_tick_events(&events);
    events
}

// ---- マーカー ----

fn view_markers(app: &GsgApp) -> Vec<landmarks::LandmarkMarker> {
    let view = OverlayView { camera: &app.camera, rect: app.last_map_rect, map_size: (app.world.map_width, app.world.map_height) };
    landmarks::build_landmark_markers(&view, &app.world)
}

#[test]
fn markers_are_drawn_only_for_provinces_whose_tags_have_a_pictogram() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("markers", Data::Tagged);
    let (cap, metro, port, cjp_cap) = (fx.cap, fx.metro, fx.port, fx.cjp_cap);
    fx.app.camera.reset();
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    t += 0.05;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    let markers = view_markers(&fx.app);
    let mut shown: Vec<u16> = markers.iter().map(|m| m.province.0).collect();
    shown.sort();
    let mut want = vec![cap.0, metro.0, cjp_cap.0];
    want.sort();
    assert_eq!(shown, want, "首都 2 つと大都市だけにマーカーが出る (絵のない「港」と無タグの県には出ない)");
    assert!(!shown.contains(&port.0));
    for m in &markers {
        assert!(m.side >= 20.0 && m.side <= 24.0, "既定の拡大率で 20〜24px: {}", m.side);
        assert!(app_map(&fx.app).contains(m.center), "マーカーは地図の矩形の内側: {m:?}");
        assert_eq!(m.icons.len(), 1);
    }
    // 配置は 4px 格子 (縁も含めて整数ピクセル)。
    let rects = landmarks::marker_rects(&markers[0]);
    assert!(rects.iter().all(|r| r.min.x.fract() == 0.0 && r.min.y.fract() == 0.0));
    // 描画まで通る (パニックしない)。
    frame_sized(&ctx, &mut fx.app, COMPACT, vec![], t + 0.05);
    assert!(!view_markers(&fx.app).is_empty(), "コンパクトでも描かれる");
}

fn app_map(app: &GsgApp) -> Rect {
    app.last_map_rect.expand(24.0)
}

#[test]
fn no_markers_without_tags_and_nothing_changes_for_scenarios_without_modifiers() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("plain", Data::Plain);
    fx.app.camera.reset();
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    assert!(view_markers(&fx.app).is_empty(), "州タグが無ければマーカーは 1 つも出ない");
    assert!(!fx.app.world.modifiers().is_present());
    let bar = fx.app.player_bar().unwrap().resource.unwrap();
    assert!(!bar.breakdown, "修正値が無ければ物資のセルは内訳カードを開かない");
    // 物資セルのタップは従来どおり詳細の固定表示 (参照セル)。
    t += 0.05;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    t += 0.05;
    let r1 = ctx.memory(|m| m.area_rect(hud::tl_row1_id())).expect("row1");
    let supply = Pos2::new(r1.left() + 20.0, r1.center().y);
    tap(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    assert!(fx.app.breakdown.is_none());
    assert!(crate::ui::widgets::pinned_tip(&ctx).is_some_and(|p| p.tip.title.contains("物資")));
}

#[test]
fn a_tag_without_a_pictogram_alone_draws_no_markers() {
    let fx = fixture("port_only", Data::Tagged);
    let tags = fx.app.world.tag_names();
    assert!(tags.iter().any(|t| landmarks::tag_icon(t).is_some()));
    assert!(landmarks::tag_icon("port").is_none());
    assert!(landmarks::province_landmarks(&fx.app.world, fx.port).is_empty());
    assert_eq!(landmarks::province_landmarks(&fx.app.world, fx.cap).len(), 1);
}

// ---- 内訳カード (タップだけで開く) ----

#[test]
fn tapping_the_supply_cell_opens_the_breakdown_card_without_hover_and_it_closes_three_ways() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("card_supply", Data::Tagged);
    let ejp = realm(&fx.app, "EJP");
    let hash = fx.app.world.state_hash();
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    t += 0.05;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    t += 0.05;
    let r1 = ctx.memory(|m| m.area_rect(hud::tl_row1_id())).expect("row1");
    let supply = Pos2::new(r1.left() + 20.0, r1.center().y);

    tap(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    let state = fx.app.breakdown.expect("タップで内訳カードが開く");
    assert_eq!(state.target, BreakdownTarget::income(ejp, ResourceId::MAIN));
    assert!(card_visible(&ctx));
    let card = card_rect(&ctx);
    assert!(Rect::from_min_size(Pos2::ZERO, DESKTOP).contains_rect(card), "画面内に収まる: {card:?}");
    t += 0.1;
    let texts = frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t).into_iter().map(|(s, _)| s).collect::<Vec<_>>().join("\n");
    for needle in ["基礎値", "合計", "首都"] {
        assert!(texts.contains(needle), "カードに `{needle}` がある:\n{texts}");
    }
    // 1. もう一度タップ。
    tap(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    assert!(fx.app.breakdown.is_none(), "同じ入口をもう一度タップすると閉じる");
    assert!(!card_visible(&ctx));
    // 2. × (右上の閉じるボタン)。
    tap(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    let card = card_rect(&ctx);
    let cross = Pos2::new(card.right() - 12.0, card.top() + 16.0);
    tap(&ctx, &mut fx.app, DESKTOP, cross, &mut t);
    assert!(fx.app.breakdown.is_none(), "× で閉じる");
    // 3. Esc。
    tap(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    assert!(fx.app.breakdown.is_some());
    t += 0.1;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![crate::tests::key(egui::Key::Escape)], t);
    assert!(fx.app.breakdown.is_none(), "Esc で閉じる");
    assert_eq!(fx.app.world.state_hash(), hash, "内訳カードを開閉しても World は変わらない");
}

#[test]
fn province_panel_rows_open_the_breakdown_of_the_holder() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("card_province", Data::Tagged);
    let ejp = realm(&fx.app, "EJP");
    fx.app.selected = fx.cap;
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    let income = find_text(&ctx, &mut fx.app, DESKTOP, "日収", &mut t);
    tap(&ctx, &mut fx.app, DESKTOP, income, &mut t);
    let s = fx.app.breakdown.expect("日収の行のタップで内訳カード");
    assert_eq!((s.target.realm, s.target.kind), (ejp, ModifierKind::ResourceIncome));
    // 要所の行 (首都の★)。
    fx.app.breakdown = None;
    let landmark = find_text(&ctx, &mut fx.app, DESKTOP, "要所", &mut t);
    tap(&ctx, &mut fx.app, DESKTOP, landmark, &mut t);
    let s = fx.app.breakdown.expect("要所の行のタップで内訳カード");
    assert_eq!(s.target.realm, ejp);
    assert_eq!(s.target.kind, ModifierKind::ResourceIncome, "首都・大都市の修正値は収入に効く");
    // 他国の県でも、支配者の収入の内訳を開ける。
    fx.app.breakdown = None;
    fx.app.selected = fx.cjp_cap;
    let landmark = find_text(&ctx, &mut fx.app, DESKTOP, "要所", &mut t);
    tap(&ctx, &mut fx.app, DESKTOP, landmark, &mut t);
    let s = fx.app.breakdown.expect("他国の県でも開く");
    assert_eq!(s.target.realm, fx.app.world.province(fx.cjp_cap).unwrap().controller.unwrap());
    // タグのない県には 要所 の行がない。
    fx.app.breakdown = None;
    fx.app.selected = fx.port;
    t += 0.1;
    let texts = frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    assert!(!texts.iter().any(|(s, _)| s.contains("要所")), "絵のあるタグがなければ 要所 の行は出ない");
}

#[test]
fn army_panel_outlook_row_and_combat_strip_open_attack_breakdowns_with_the_opposing_realm() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("card_outlook", Data::Tagged);
    let (ejp, cjp) = (realm(&fx.app, "EJP"), realm(&fx.app, "CJP"));
    fx.app.run_line("war EJP CJP");
    let own = own_units(&fx.app, "EJP");
    fx.app.selection.set_many(own);
    fx.app.selected = ProvinceId(23);
    fx.app.camera.reset();
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    let preview = fx.app.attack_preview_at(ProvinceId(23)).expect("敵駐留地への攻撃見通し");
    assert_eq!(world_top(&fx.app, preview.attacker), ejp);
    assert_eq!(preview.defender.map(|d| world_top(&fx.app, d)), Some(cjp));

    let outlook = find_text(&ctx, &mut fx.app, DESKTOP, "攻撃見通し", &mut t);
    tap(&ctx, &mut fx.app, DESKTOP, outlook, &mut t);
    let s = fx.app.breakdown.expect("攻撃見通しの行のタップで内訳カード");
    assert_eq!(s.target.kind, ModifierKind::UnitAttack);
    assert_eq!(world_top(&fx.app, s.target.realm), ejp);
    assert!(s.peer.is_some_and(|p| world_top(&fx.app, p) == cjp), "相手の陣営が切替に並ぶ: {s:?}");
    t += 0.1;
    let texts = frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t).into_iter().map(|(s, _)| s).collect::<Vec<_>>().join("\n");
    assert!(texts.contains("攻撃"), "攻撃の内訳が出る:\n{texts}");
    // 同じ行をもう一度タップすれば閉じる。
    let outlook = find_text(&ctx, &mut fx.app, DESKTOP, "攻撃見通し", &mut t);
    tap(&ctx, &mut fx.app, DESKTOP, outlook, &mut t);
    assert!(fx.app.breakdown.is_none());
}

fn world_top(app: &GsgApp, r: RealmId) -> RealmId {
    app.world.top_realm(r)
}

#[test]
fn card_fits_the_compact_layout_and_closes_other_popups() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("card_compact", Data::Tagged);
    let ejp = realm(&fx.app, "EJP");
    let screen = Rect::from_min_size(Pos2::ZERO, COMPACT);
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, COMPACT, vec![], t);
    // 候補になる入口 (物資・要所・日収) を順に開き、どれでも画面内に収まることを見る。
    fx.app.log_open = true;
    for target in [
        BreakdownTarget::income(ejp, ResourceId::MAIN),
        BreakdownTarget::of(ejp, ModifierKind::UnitAttack),
        BreakdownTarget::of(ejp, ModifierKind::RecruitCost),
    ] {
        t += 0.1;
        fx.app.breakdown = Some(BreakdownState::new(target));
        frame_sized(&ctx, &mut fx.app, COMPACT, vec![], t);
        t += 0.1;
        frame_sized(&ctx, &mut fx.app, COMPACT, vec![], t);
        assert!(card_visible(&ctx), "{target:?}");
        let card = card_rect(&ctx);
        assert!(screen.contains_rect(card), "{target:?}: カード {card:?} が 844x390 からはみ出している");
        assert!(card.width() <= breakdown::card_width(COMPACT.x, true) + 1.0);
        assert!(card.top() >= theme::TOAST_TOP_COMPACT, "上のトースト領域を避ける: {card:?}");
        assert!(!fx.app.log_open, "コンパクトでは他のポップアップを閉じる");
        fx.app.log_open = true;
    }
    // 上の 2 段の上部バーとは重ならない。
    for id in [hud::tl_row1_id(), hud::tl_row2_id(), hud::tr_row1_id(), hud::tr_row2_id()] {
        if let Some(r) = ctx.memory(|m| m.area_rect(id)).filter(|_| area_visible(&ctx, id)) {
            assert!(!overlaps(r, card_rect(&ctx)), "カード {:?} が上部バー {r:?} に重なる", card_rect(&ctx));
        }
    }
    // タップで開き、× で閉じる。
    fx.app.breakdown = None;
    fx.app.log_open = false;
    t += 0.1;
    frame_sized(&ctx, &mut fx.app, COMPACT, vec![], t);
    let r1 = ctx.memory(|m| m.area_rect(hud::tl_row1_id())).expect("row1");
    let supply = Pos2::new(r1.left() + 20.0, r1.center().y);
    tap(&ctx, &mut fx.app, COMPACT, supply, &mut t);
    assert!(fx.app.breakdown.is_some(), "コンパクトでもタップで開く");
    let card = card_rect(&ctx);
    tap(&ctx, &mut fx.app, COMPACT, Pos2::new(card.right() - 12.0, card.top() + 16.0), &mut t);
    assert!(fx.app.breakdown.is_none(), "コンパクトでも × で閉じる");
}

#[test]
fn breakdown_is_hidden_while_a_modal_is_up_and_reset_on_restart() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("card_modal", Data::Tagged);
    let ejp = realm(&fx.app, "EJP");
    fx.app.breakdown = Some(BreakdownState::new(BreakdownTarget::income(ejp, ResourceId::MAIN)));
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    t += 0.1;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    assert!(card_visible(&ctx));
    fx.app.confirm = Some(Confirm::Quit);
    t += 0.1;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    t += 0.1;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    assert!(!card_visible(&ctx), "確認ダイアログの間は内訳カードを描かない");
    fx.app.confirm = None;
    fx.app.begin_match(Some(ejp));
    assert!(fx.app.breakdown.is_none(), "対局を始め直すと内訳カードは閉じる");
}

// ---- 首都陥落のトースト ----

#[test]
fn capital_fall_and_recapture_notify_the_player_with_a_red_then_normal_toast() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("toast_player", Data::Tagged);
    let (cap, ejp) = (fx.cap, realm(&fx.app, "EJP"));
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    assert!(fx.app.toast_pending.is_none());

    let events = fall_of(&mut fx.app, cap, "CJP");
    assert!(
        events.iter().any(|e| matches!(e, WorldEvent::ModifierAdded { realm, modifier, .. } if *realm == ejp && modifier == "capital_lost")),
        "データ駆動の on_actions で首都陥落の修正値が付く: {events:?}"
    );
    let (text, error) = fx.app.toast_pending.clone().expect("自陣営の首都陥落はトーストになる");
    assert!(error, "自陣営に不利な知らせは赤");
    assert!(text.contains("東日本連邦") && text.contains("90日間"), "{text}");
    assert_eq!(fx.app.last_notice().map(|n| (n.error, n.minor)), Some((true, false)));
    // 1 行のトーストとして描かれる。
    t += 0.1;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    t += 0.1;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    assert!(layer_visible(&ctx, egui::Order::Foreground, hud::toast_id()), "トーストが出ている");
    let rect = ctx.memory(|m| m.area_rect(hud::toast_id())).unwrap();
    assert!(rect.height() <= theme::MIN_TOUCH + 2.0 * theme::SPACE_XS + 1.0, "トーストは 1 行: {rect:?}");
    assert!(fx.app.world.has_active_modifier(ejp, "capital_lost"), "修正値が実際に付いている");

    // 奪還: 解除の知らせ (赤ではない)。
    fx.app.toast_pending = None;
    let events = fall_of(&mut fx.app, cap, "EJP");
    assert!(events.iter().any(|e| matches!(e, WorldEvent::ModifierRemoved { realm, modifier, .. } if *realm == ejp && modifier == "capital_lost")));
    let (text, error) = fx.app.toast_pending.clone().expect("奪還もトースト");
    assert!(!error, "自陣営に有利な知らせは赤くない");
    assert!(text.contains("解除"), "{text}");
}

#[test]
fn other_realms_capital_falls_are_history_only_unless_they_are_at_war_with_the_player() {
    let mut fx = fixture("toast_others", Data::Tagged);
    let cjp_cap = fx.cjp_cap;
    // 戦争していない他国の首都陥落 (東日本が奪う) は、履歴 (minor) だけでトーストは出さない。
    let before = fx.app.notices.len();
    fx.app.toast_pending = None;
    fall_of(&mut fx.app, cjp_cap, "EJP");
    assert!(fx.app.notices.len() > before, "履歴には残る");
    assert!(fx.app.notices.back().is_some_and(|n| n.minor && !n.error));
    assert!(fx.app.toast_pending.is_none(), "関係のない他国の知らせはトーストにしない");
    // 戦争中の相手の首都が落ちたら、トーストにする (赤くはない)。
    fall_of(&mut fx.app, cjp_cap, "CJP");
    fx.app.run_line("war EJP CJP");
    fx.app.toast_pending = None;
    fall_of(&mut fx.app, cjp_cap, "EJP");
    let (_, error) = fx.app.toast_pending.clone().expect("交戦相手の首都陥落はトースト");
    assert!(!error, "相手の不幸は赤くしない");
}

#[test]
fn toast_waits_for_a_closed_modal_and_state_hash_is_untouched_by_ui() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("toast_modal", Data::Tagged);
    let cap = fx.cap;
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    fx.app.confirm = Some(Confirm::Quit);
    fall_of(&mut fx.app, cap, "CJP");
    let hash = fx.app.world.state_hash();
    for _ in 0..3 {
        t += 0.1;
        frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    }
    assert!(!layer_visible(&ctx, egui::Order::Foreground, hud::toast_id()), "ダイアログの間はトーストを出さない");
    assert_eq!(fx.app.world.state_hash(), hash, "描画だけでは World は変わらない");
}

// ---- 編成費・通知文 ----

#[test]
fn hud_recruit_cost_shows_the_modified_cost() {
    let plain = fixture("cost_plain", Data::Plain);
    let tagged = fixture("cost_tagged", Data::Tagged);
    let base = plain.app.player_bar().unwrap().resource.unwrap().recruit_cost;
    let bar = tagged.app.player_bar().unwrap().resource.unwrap();
    assert_ne!(bar.recruit_cost, base, "編成費半減の修正値があれば表示も変わる: {} / {}", bar.recruit_cost, base);
    let p = tagged.app.player.unwrap();
    assert_eq!(bar.recruit_cost, hud::amounts_text(&tagged.app.world, &tagged.app.world.recruit_costs(p, gsg_core::UnitTypeId(0))));
    let half: Fixed = "0.5".parse().unwrap();
    let halved = tagged.app.world.scenario().rules.recruit_cost() * half;
    assert_eq!(tagged.app.world.recruit_costs(p, gsg_core::UnitTypeId(0)).first().copied(), Some(halved));
}

#[test]
fn modifier_notes_use_the_data_name_and_remaining_days() {
    let fx = fixture("notes", Data::Tagged);
    let ejp = realm(&fx.app, "EJP");
    let w = &fx.app.world;
    let added = WorldEvent::ModifierAdded { realm: ejp, modifier: "capital_lost".into(), until_day: Some(w.clock().day_index() + 90) };
    let text = crate::event_note(w, &added, UiMode::Player).expect("通知文がある");
    assert!(text.contains("東日本連邦") && text.contains("90日間"), "{text}");
    assert!(!text.contains("[capital_lost]"), "プレイヤー向けには [ID] の添え字を付けない: {text}");
    let dev = crate::event_note(w, &added, UiMode::Developer).unwrap();
    assert!(dev.contains("[capital_lost]"), "開発者向けには [ID] を添える: {dev}");
    let forever = WorldEvent::ModifierAdded { realm: ejp, modifier: "drill".into(), until_day: None };
    assert!(crate::event_note(w, &forever, UiMode::Player).unwrap().contains("発生"));
    let expired = WorldEvent::ModifierRemoved { realm: ejp, modifier: "capital_lost".into(), expired: true };
    assert!(crate::event_note(w, &expired, UiMode::Player).unwrap().contains("期限切れ"));
    let removed = WorldEvent::ModifierRemoved { realm: ejp, modifier: "capital_lost".into(), expired: false };
    assert!(crate::event_note(w, &removed, UiMode::Player).unwrap().contains("解除"));
}
