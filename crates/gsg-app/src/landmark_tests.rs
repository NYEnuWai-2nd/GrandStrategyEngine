//! M5a Step 2: 要所のマーカー・内訳カード・首都陥落のトーストの流れのテスト。
//!
//! `flow_tests` の子モジュール (非公開の補助関数をそのまま使う)。試作シナリオを一時フォルダへ写し、
//! そこへ州タグ・修正値・`on_actions` を足した試験用のシナリオを使う (データは `assets/` を書き換えない)。
use std::path::Path;

use super::*;
use crate::tests::TestTempDir;
use crate::ui::breakdown::{BreakdownState, BreakdownTarget};
use crate::ui::inspect::{self, InspectPage};
use crate::ui::hud::OverlayView;
use crate::ui::icons::Icon;
use crate::ui::landmarks;
use crate::ui::theme;
use gsg_core::{Fixed, ModifierKind, ResourceId, WorldEvent};

const MODIFIERS: &str = r#"{
  "modifiers": [
    { "id": "capital", "effects": [ { "target": "resource_income", "add": 3 } ] },
    { "id": "metropolis", "effects": [ { "target": "resource_income", "mult": 0.5 } ] },
    { "id": "capital_lost", "effects": [
        { "target": "unit_attack", "mult": -0.5 }, { "target": "unit_defense", "mult": -0.5 } ] },
    { "id": "drill", "effects": [ { "target": "recruit_cost", "mult": -0.5 } ] },
    { "id": "temporary_capital", "effects": [ { "target": "resource_income", "add": 1 } ] }
  ],
  "province_tags": { "capital": ["capital"], "metropolis": ["metropolis"], "@temporary_capital": ["temporary_capital"] }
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
    /// `Tagged` から勝利点 (`victory_points`) をすべて外したもの (勝利点の行が出ないシナリオ)。
    TaggedNoVp,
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

pub(super) fn copy_dir(from: &Path, to: &Path) {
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
        if data == Data::TaggedNoVp {
            p.as_object_mut().unwrap().remove("victory_points");
        }
        if data != Data::Plain {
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
    if data != Data::Plain {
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

pub(super) fn frame_sized(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, events: Vec<egui::Event>, time: f64) -> Vec<(String, Rect)> {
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
pub(super) fn find_text(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, needle: &str, t: &mut f64) -> Pos2 {
    *t += 0.05;
    let texts = frame_sized(ctx, app, size, vec![], *t);
    texts
        .iter()
        .find(|(s, _)| s.contains(needle))
        .map(|(_, r)| r.center())
        .unwrap_or_else(|| panic!("`{needle}` の文字が画面にない:\n{}", texts.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>().join(" | ")))
}

/// 指 1 本のタップ (押して 0.1 秒で離す。ホバーの前振りは無い: 押下と同じフレームでポインタが現れる)。
pub(super) fn tap(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, pos: Pos2, t: &mut f64) {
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

pub(super) const DESKTOP: egui::Vec2 = egui::vec2(1280.0, 800.0);
pub(super) const COMPACT: egui::Vec2 = egui::vec2(844.0, 390.0);

pub(super) fn card_visible(ctx: &egui::Context) -> bool {
    layer_visible(ctx, egui::Order::Foreground, inspect::card_id())
}

pub(super) fn card_rect(ctx: &egui::Context) -> Rect {
    ctx.memory(|m| m.area_rect(inspect::card_id())).expect("内訳カードがある")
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
        // 既定の拡大率 (1280×800 の全体表示) は遠景なので、部隊の小さな記号に合わせた 16px。近づくと 20〜24px。
        assert!(m.side >= 16.0 && m.side <= 24.0 && (m.side / 4.0).fract() == 0.0, "既定の拡大率で 16〜24px: {}", m.side);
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
    assert!(!fx.app.inspect.is_open());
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
    let state = fx.app.inspect.root_breakdown().expect("タップで内訳カードが開く");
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
    assert!(!fx.app.inspect.is_open(), "同じ入口をもう一度タップすると閉じる");
    assert!(!card_visible(&ctx));
    // 2. × (右上の閉じるボタン)。
    tap(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    let card = card_rect(&ctx);
    let cross = Pos2::new(card.right() - 12.0, card.top() + 16.0);
    tap(&ctx, &mut fx.app, DESKTOP, cross, &mut t);
    assert!(!fx.app.inspect.is_open(), "× で閉じる");
    // 3. Esc。
    tap(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    assert!(fx.app.inspect.is_open());
    t += 0.1;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![crate::tests::key(egui::Key::Escape)], t);
    assert!(!fx.app.inspect.is_open(), "Esc で閉じる");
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
    let s = fx.app.inspect.root_breakdown().expect("日収の行のタップで内訳カード");
    assert_eq!((s.target.realm, s.target.kind), (ejp, ModifierKind::ResourceIncome));
    // 要所の行 (首都の★)。
    fx.app.inspect.close();
    let landmark = find_text(&ctx, &mut fx.app, DESKTOP, "要所", &mut t);
    tap(&ctx, &mut fx.app, DESKTOP, landmark, &mut t);
    let s = fx.app.inspect.root_breakdown().expect("要所の行のタップで内訳カード");
    assert_eq!(s.target.realm, ejp);
    assert_eq!(s.target.kind, ModifierKind::ResourceIncome, "首都・大都市の修正値は収入に効く");
    // 他国の県でも、支配者の収入の内訳を開ける。
    fx.app.inspect.close();
    fx.app.selected = fx.cjp_cap;
    let landmark = find_text(&ctx, &mut fx.app, DESKTOP, "要所", &mut t);
    tap(&ctx, &mut fx.app, DESKTOP, landmark, &mut t);
    let s = fx.app.inspect.root_breakdown().expect("他国の県でも開く");
    assert_eq!(s.target.realm, fx.app.world.province(fx.cjp_cap).unwrap().controller.unwrap());
    // タグのない県には 要所 の行がない。
    fx.app.inspect.close();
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
    let s = fx.app.inspect.root_breakdown().expect("攻撃見通しの行のタップで内訳カード");
    assert_eq!(s.target.kind, ModifierKind::UnitAttack);
    assert_eq!(world_top(&fx.app, s.target.realm), ejp);
    assert!(s.peer.is_some_and(|p| world_top(&fx.app, p) == cjp), "相手の陣営が切替に並ぶ: {s:?}");
    t += 0.1;
    let texts = frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t).into_iter().map(|(s, _)| s).collect::<Vec<_>>().join("\n");
    assert!(texts.contains("攻撃"), "攻撃の内訳が出る:\n{texts}");
    // 同じ行をもう一度タップすれば閉じる。
    let outlook = find_text(&ctx, &mut fx.app, DESKTOP, "攻撃見通し", &mut t);
    tap(&ctx, &mut fx.app, DESKTOP, outlook, &mut t);
    assert!(!fx.app.inspect.is_open());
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
        fx.app.inspect.pin(InspectPage::Breakdown(BreakdownState::new(target)));
        frame_sized(&ctx, &mut fx.app, COMPACT, vec![], t);
        t += 0.1;
        frame_sized(&ctx, &mut fx.app, COMPACT, vec![], t);
        assert!(card_visible(&ctx), "{target:?}");
        let card = card_rect(&ctx);
        assert!(screen.contains_rect(card), "{target:?}: カード {card:?} が 844x390 からはみ出している");
        assert!(card.width() <= inspect::card_width(COMPACT.x, true) + 1.0);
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
    fx.app.inspect.close();
    fx.app.log_open = false;
    t += 0.1;
    frame_sized(&ctx, &mut fx.app, COMPACT, vec![], t);
    let r1 = ctx.memory(|m| m.area_rect(hud::tl_row1_id())).expect("row1");
    let supply = Pos2::new(r1.left() + 20.0, r1.center().y);
    tap(&ctx, &mut fx.app, COMPACT, supply, &mut t);
    assert!(fx.app.inspect.is_open(), "コンパクトでもタップで開く");
    let card = card_rect(&ctx);
    tap(&ctx, &mut fx.app, COMPACT, Pos2::new(card.right() - 12.0, card.top() + 16.0), &mut t);
    assert!(!fx.app.inspect.is_open(), "コンパクトでも × で閉じる");
}

#[test]
fn breakdown_is_hidden_while_a_modal_is_up_and_reset_on_restart() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("card_modal", Data::Tagged);
    let ejp = realm(&fx.app, "EJP");
    fx.app.inspect.pin(InspectPage::Breakdown(BreakdownState::new(BreakdownTarget::income(ejp, ResourceId::MAIN))));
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
    assert!(!fx.app.inspect.is_open(), "対局を始め直すと内訳カードは閉じる");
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
    let (text, error, _) = fx.app.toast_pending.clone().expect("自陣営の首都陥落はトーストになる");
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
    let (text, error, _) = fx.app.toast_pending.clone().expect("奪還もトースト");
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
    let (_, error, _) = fx.app.toast_pending.clone().expect("交戦相手の首都陥落はトースト");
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

// ---- 臨時首都 (M5a Step 4): ☆ のマーカー・県パネル・遷都のトースト ----

fn temp_capital(app: &GsgApp, name: &str) -> Option<ProvinceId> {
    app.world.temporary_capital(realm(app, name))
}

/// 地図の上のマーカーのうち、絵 `icon` を含むものの県 (ID 順)。
fn markers_with(app: &GsgApp, icon: Icon) -> Vec<ProvinceId> {
    let mut v: Vec<ProvinceId> = view_markers(app).iter().filter(|m| m.icons.contains(&icon)).map(|m| m.province).collect();
    v.sort();
    v.dedup();
    v
}

fn settle(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, t: &mut f64) {
    for _ in 0..2 {
        *t += 0.05;
        frame_sized(ctx, app, size, vec![], *t);
    }
}

#[test]
fn hollow_star_marks_only_the_temporary_capital_and_only_while_it_exists() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("tc_markers", Data::Tagged);
    let (cap, cjp_cap) = (fx.cap, fx.cjp_cap);
    fx.app.camera.reset();
    let mut t = 1.0;
    settle(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert!(temp_capital(&fx.app, "EJP").is_none(), "首都が無事なら臨時首都は無い");
    assert!(markers_with(&fx.app, Icon::StarHollow).is_empty(), "臨時首都が無ければ ☆ は 1 つも出ない");
    assert_eq!(markers_with(&fx.app, Icon::Star), {
        let mut v = vec![cap, cjp_cap];
        v.sort();
        v
    });

    // 首都が陥落すると、★ は占領中の首都に残り (赤枠)、☆ は臨時首都に出る。
    fall_of(&mut fx.app, cap, "CJP");
    let temp = temp_capital(&fx.app, "EJP").expect("首都を失った陣営には臨時首都ができる");
    assert_ne!(temp, cap);
    settle(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert_eq!(markers_with(&fx.app, Icon::StarHollow), vec![temp], "☆ は臨時首都だけ");
    assert!(markers_with(&fx.app, Icon::Star).contains(&cap), "★ は占領された本来の首都に残る");
    let markers = view_markers(&fx.app);
    let original = markers.iter().find(|m| m.province == cap).expect("本来の首都のマーカー");
    assert!(original.occupied && original.icons == vec![Icon::Star], "占領中の本来の首都は ★ のまま赤枠: {original:?}");
    let hollow = markers.iter().find(|m| m.province == temp).expect("臨時首都のマーカー");
    assert!(!hollow.occupied && hollow.icons.contains(&Icon::StarHollow), "{hollow:?}");
    // 描画まで通る (デスクトップ・コンパクト)。
    for size in [DESKTOP, COMPACT] {
        t += 0.05;
        frame_sized(&ctx, &mut fx.app, size, vec![], t);
    }

    // 臨時首都も落ちると ☆ は次の県へ移る (常に 1 つ)。
    let first = temp;
    fall_of(&mut fx.app, first, "CJP");
    let next = temp_capital(&fx.app, "EJP").expect("次の候補");
    assert_ne!(next, first);
    settle(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert_eq!(markers_with(&fx.app, Icon::StarHollow), vec![next]);

    // 本来の首都を奪還すると ☆ は消え、★ は通常の枠に戻る。
    fall_of(&mut fx.app, cap, "EJP");
    assert!(temp_capital(&fx.app, "EJP").is_none());
    settle(&ctx, &mut fx.app, DESKTOP, &mut t);
    assert!(markers_with(&fx.app, Icon::StarHollow).is_empty(), "奪還すると ☆ は消える");
    let back = view_markers(&fx.app).into_iter().find(|m| m.province == cap).expect("★ は残る");
    assert!(!back.occupied && back.icons == vec![Icon::Star]);
}

#[test]
fn hollow_star_markers_never_overlap_the_other_markers() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("tc_overlap", Data::Tagged);
    fall_of(&mut fx.app, fx.cap, "CJP");
    fx.app.camera.reset();
    let mut t = 1.0;
    settle(&ctx, &mut fx.app, DESKTOP, &mut t);
    let rects: Vec<Rect> = view_markers(&fx.app)
        .iter()
        .flat_map(|m| landmarks::marker_rects(m).into_iter().map(|r| (m.province, r)).collect::<Vec<_>>())
        .map(|(_, r)| r)
        .collect();
    assert!(rects.len() >= 4, "★★ + 街並み + ☆: {}", rects.len());
    for (i, a) in rects.iter().enumerate() {
        assert!(rects[i + 1..].iter().all(|b| !a.intersects(*b)), "マーカーが重なっている: {a:?}");
    }
}

#[test]
fn province_panel_names_original_and_temporary_capitals_and_shows_victory_points() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("tc_panel", Data::Tagged);
    let (cap, ejp) = (fx.cap, realm(&fx.app, "EJP"));
    let mut t = 1.0;
    let texts_of = |fx: &mut Fx, ctx: &egui::Context, t: &mut f64, size| -> Vec<String> {
        *t += 0.1;
        frame_sized(ctx, &mut fx.app, size, vec![], *t);
        *t += 0.1;
        frame_sized(ctx, &mut fx.app, size, vec![], *t).into_iter().map(|(s, _)| s).collect()
    };
    // 無事な首都: 「首都」(「本来の首都」とは呼び分けない)。勝利点の行がある。
    fx.app.selected = cap;
    for size in [DESKTOP, COMPACT] {
        let texts = texts_of(&mut fx, &ctx, &mut t, size);
        assert!(texts.iter().any(|s| s == "首都"), "{texts:?}");
        assert!(!texts.iter().any(|s| s.contains("本来の首都") || s.contains("臨時首都")), "{texts:?}");
        assert!(texts.iter().any(|s| s == "勝利点"), "勝利点の行: {texts:?}");
        let vp = fx.app.world.province_victory_points(cap).to_string();
        assert!(texts.contains(&vp), "勝利点の値 {vp}: {texts:?}");
    }

    // 陥落後: 占領された首都は「本来の首都」、遷都先は「臨時首都」(タップで収入の内訳)。
    fall_of(&mut fx.app, cap, "CJP");
    let temp = temp_capital(&fx.app, "EJP").expect("臨時首都");
    for size in [DESKTOP, COMPACT] {
        fx.app.selected = cap;
        let texts = texts_of(&mut fx, &ctx, &mut t, size);
        assert!(texts.iter().any(|s| s == "本来の首都"), "{texts:?}");
        fx.app.selected = temp;
        let texts = texts_of(&mut fx, &ctx, &mut t, size);
        assert!(texts.iter().any(|s| s.contains("臨時首都")), "{texts:?}");
        assert!(texts.iter().any(|s| s == "勝利点"), "{texts:?}");
    }
    fx.app.inspect.close();
    // コンパクトではトーストが県パネルの上に重なるので、消してからタップする。
    fx.app.toast = None;
    fx.app.toast_pending = None;
    let landmark = find_text(&ctx, &mut fx.app, COMPACT, "要所", &mut t);
    tap(&ctx, &mut fx.app, COMPACT, landmark, &mut t);
    let s = fx.app.inspect.root_breakdown().expect("臨時首都の要所の行のタップで内訳カード (コンパクトでも)");
    assert_eq!((s.target.realm, s.target.kind), (ejp, ModifierKind::ResourceIncome));
    let card = fx.app.world.modifier_breakdown(ejp, s.target.target());
    assert!(
        card.contributions.iter().any(|c| matches!(c.source, gsg_core::ModifierSource::TemporaryCapital { province } if province == temp)),
        "内訳に臨時首都の出典がある"
    );

    // 奪還すれば元に戻る。
    fx.app.inspect.close();
    fall_of(&mut fx.app, cap, "EJP");
    fx.app.selected = cap;
    let texts = texts_of(&mut fx, &ctx, &mut t, DESKTOP);
    assert!(texts.iter().any(|s| s == "首都") && !texts.iter().any(|s| s.contains("本来の首都")), "{texts:?}");
}

#[test]
fn no_victory_point_row_in_scenarios_without_victory_points() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("tc_no_vp", Data::TaggedNoVp);
    assert!(!landmarks::has_victory_points(&fx.app.world));
    let ejp = realm(&fx.app, "EJP");
    let mut t = 1.0;
    for size in [DESKTOP, COMPACT] {
        for province in [fx.cap, fx.metro, fx.port] {
            fx.app.selected = province;
            t += 0.1;
            frame_sized(&ctx, &mut fx.app, size, vec![], t);
            t += 0.1;
            let texts = frame_sized(&ctx, &mut fx.app, size, vec![], t);
            assert!(!texts.iter().any(|(s, _)| s.contains("勝利点")), "勝利点が無いシナリオでは行を出さない");
        }
    }
    // 臨時首都は勝利点が無くても決まる (同点は ID の小さい方) し、要所の行にも出る。
    fall_of(&mut fx.app, fx.cap, "CJP");
    let temp = fx.app.world.temporary_capital(ejp).expect("勝利点が無くても臨時首都はできる");
    fx.app.selected = temp;
    t += 0.1;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    t += 0.1;
    let texts = frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    assert!(texts.iter().any(|(s, _)| s.contains("臨時首都")));
    assert!(!texts.iter().any(|(s, _)| s.contains("勝利点")));
    // 勝利点のあるシナリオでは出る。
    let with = fixture("tc_with_vp", Data::Tagged);
    assert!(landmarks::has_victory_points(&with.app.world));
}

fn notice_with<'a>(app: &'a GsgApp, needle: &str) -> Option<&'a crate::ui::hud::Notice> {
    app.notices.iter().rev().find(|n| n.text.contains(needle))
}

fn tc_event(realm: RealmId, from: Option<ProvinceId>, to: Option<ProvinceId>) -> WorldEvent {
    WorldEvent::TemporaryCapitalChanged { realm, from, to }
}

#[test]
fn relocation_and_recapture_notify_the_player_and_enemies_at_war_only() {
    let mut fx = fixture("tc_toast", Data::Tagged);
    let (cap, ejp, cjp) = (fx.cap, realm(&fx.app, "EJP"), realm(&fx.app, "CJP"));

    // 自陣営の遷都: 赤いトースト (本来の首都を失った知らせ)。県名と「臨時首都」を含む。
    let events = fall_of(&mut fx.app, cap, "CJP");
    let temp = temp_capital(&fx.app, "EJP").expect("臨時首都");
    assert!(events.contains(&tc_event(ejp, None, Some(temp))), "コアが遷都のイベントを出す: {events:?}");
    let n = notice_with(&fx.app, "遷都").expect("遷都の通知");
    let name = crate::ui::province_display(&fx.app.world, temp, UiMode::Player);
    assert!(n.text.contains("東日本連邦") && n.text.contains(&name) && n.text.contains("臨時首都"), "{}", n.text);
    assert!(n.error && !n.minor, "自陣営の遷都は赤いトースト: {n:?}");
    fx.app.toast_pending = None;
    fx.app.report_tick_events(&[tc_event(ejp, None, Some(temp))]);
    let (text, error, _) = fx.app.toast_pending.clone().expect("トーストになる");
    assert!(error && text.contains("遷都"), "{text}");

    // 奪還: 赤くないトースト。
    let events = fall_of(&mut fx.app, cap, "EJP");
    assert!(events.contains(&tc_event(ejp, Some(temp), None)), "{events:?}");
    let n = notice_with(&fx.app, "奪還").expect("奪還の通知");
    assert!(n.text.contains("東日本連邦") && n.text.contains("本来の首都を奪還しました"), "{}", n.text);
    assert!(!n.error && !n.minor, "{n:?}");
    fx.app.toast_pending = None;
    fx.app.report_tick_events(&[tc_event(ejp, Some(temp), None)]);
    let (text, error, _) = fx.app.toast_pending.clone().expect("奪還もトースト");
    assert!(!error && text.contains("奪還"), "{text}");

    // 全土を失って臨時首都が消えた (本来の首都は敵のまま) ときは「奪還」と言わない。
    fall_of(&mut fx.app, cap, "CJP");
    let before = fx.app.notices.len();
    fx.app.report_tick_events(&[tc_event(ejp, Some(temp), None)]);
    assert!(fx.app.notices.len() > before);
    let n = fx.app.notices.back().unwrap();
    assert!(n.text.contains("失いました") && !n.text.contains("奪還"), "{}", n.text);

    // 戦争していない他国の遷都は履歴だけ。
    let other = ProvinceId(fx.cjp_cap.0 + 1);
    let before = fx.app.notices.len();
    fx.app.toast_pending = None;
    fx.app.report_tick_events(&[tc_event(cjp, None, Some(other))]);
    assert!(fx.app.notices.len() > before, "履歴には残る");
    assert!(fx.app.notices.back().is_some_and(|n| n.minor && !n.error && n.text.contains("遷都")));
    assert!(fx.app.toast_pending.is_none(), "関係のない他国の遷都はトーストにしない");
    // 戦争中の相手の遷都はトースト (赤くはない)。
    fx.app.run_line("war EJP CJP");
    fx.app.toast_pending = None;
    fx.app.report_tick_events(&[tc_event(cjp, None, Some(other))]);
    let (text, error, _) = fx.app.toast_pending.clone().expect("交戦相手の遷都はトースト");
    assert!(!error && text.contains("中日本") || text.contains("遷都"), "{text}");
    assert!(!error, "相手の遷都は赤くしない");
    // 相手の奪還も同じ (履歴 + トースト)。
    fx.app.toast_pending = None;
    fx.app.report_tick_events(&[tc_event(cjp, Some(other), None)]);
    assert!(fx.app.toast_pending.is_some());
}

#[test]
fn temporary_capital_toast_waits_for_a_closed_modal() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("tc_toast_modal", Data::Tagged);
    let (cap, ejp) = (fx.cap, realm(&fx.app, "EJP"));
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    fall_of(&mut fx.app, cap, "CJP");
    let temp = temp_capital(&fx.app, "EJP").expect("臨時首都");
    fx.app.toast_pending = None;
    fx.app.toast = None;
    fx.app.confirm = Some(Confirm::Quit);
    fx.app.report_tick_events(&[tc_event(ejp, None, Some(temp))]);
    for _ in 0..3 {
        t += 0.1;
        frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    }
    assert!(!layer_visible(&ctx, egui::Order::Foreground, hud::toast_id()), "ダイアログの間はトーストを出さない");
    assert!(notice_with(&fx.app, "遷都").is_some(), "履歴には残る");
    // 閉じると出る。
    fx.app.confirm = None;
    for _ in 0..3 {
        t += 0.1;
        frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    }
    assert!(layer_visible(&ctx, egui::Order::Foreground, hud::toast_id()), "ダイアログが閉じたらトーストが出る");
    let rect = ctx.memory(|m| m.area_rect(hud::toast_id())).unwrap();
    assert!(rect.height() <= theme::MIN_TOUCH + 2.0 * theme::SPACE_XS + 1.0, "トーストは 1 行: {rect:?}");
}

#[test]
fn temporary_capital_notes_follow_the_ui_mode() {
    let fx = fixture("tc_notes", Data::Tagged);
    let ejp = realm(&fx.app, "EJP");
    let w = &fx.app.world;
    let p = fx.metro;
    let moved = tc_event(ejp, None, Some(p));
    let player = crate::event_note(w, &moved, UiMode::Player).unwrap();
    let dev = crate::event_note(w, &moved, UiMode::Developer).unwrap();
    assert!(player.contains("遷都") && player.contains("臨時首都"), "{player}");
    assert!(dev.contains(&format!("({})", p.0)) && !player.contains(&format!("({})", p.0)), "開発者モードだけ ID を含む: {dev} / {player}");
    // 本来の首都をまだ持っている陣営の臨時首都が消えた: 「奪還」。
    let gone = tc_event(ejp, Some(p), None);
    assert!(crate::event_note(w, &gone, UiMode::Player).unwrap().contains("奪還しました"));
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
    let expired = WorldEvent::ModifierRemoved { realm: ejp, modifier: "capital_lost".into(), expired: true, lost: vec![] };
    assert!(crate::event_note(w, &expired, UiMode::Player).unwrap().contains("期限切れ"));
    let removed = WorldEvent::ModifierRemoved { realm: ejp, modifier: "capital_lost".into(), expired: false, lost: vec![] };
    assert!(crate::event_note(w, &removed, UiMode::Player).unwrap().contains("解除"));
}

// ---- UI Rev4 Step 2: 統一インスペクトカード (ホバーのプレビュー / クリックで固定 / ページと履歴) ----

fn texts_of(texts: Vec<(String, Rect)>) -> String {
    texts.into_iter().map(|(s, _)| s).collect::<Vec<_>>().join("\n")
}

/// ポインタを `pos` へ動かして 2 フレーム回し、最後のフレームの文字を返す (押さない = ホバーだけ)。
fn hover_at(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, pos: Pos2, t: &mut f64) -> String {
    *t += 0.05;
    frame_sized(ctx, app, size, vec![egui::Event::PointerMoved(pos)], *t);
    *t += 0.05;
    texts_of(frame_sized(ctx, app, size, vec![egui::Event::PointerMoved(pos)], *t))
}

#[test]
fn hover_previews_the_card_and_a_click_pins_it_with_the_same_content() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("inspect_hover", Data::Tagged);
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    t += 0.05;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    let r1 = ctx.memory(|m| m.area_rect(hud::tl_row1_id())).expect("row1");
    let supply = Pos2::new(r1.left() + 20.0, r1.center().y);
    let away = Pos2::new(640.0, 600.0);

    // 1. ホバーだけ: 即プレビュー。固定はしない。「クリックで固定」のヒントが付き、× は無い。
    let preview = hover_at(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    assert!(card_visible(&ctx), "ホバーで即プレビュー");
    assert!(!fx.app.inspect.is_open(), "固定はしない");
    for needle in ["基礎値", "合計", "首都", inspect::PREVIEW_HINT] {
        assert!(preview.contains(needle), "プレビューに `{needle}`:\n{preview}");
    }
    // プレビューは操作を受けない: カードの上をクリックしても何も起きない (背後の地図へ素通しになる)。
    let card = card_rect(&ctx);
    assert!(Rect::from_min_size(Pos2::ZERO, DESKTOP).contains_rect(card), "画面内: {card:?}");

    // 2. ポインタを外すとプレビューは消える。
    let gone = hover_at(&ctx, &mut fx.app, DESKTOP, away, &mut t);
    assert!(!gone.contains(inspect::PREVIEW_HINT) && !gone.contains("基礎値"), "外すと消える:\n{gone}");
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![egui::Event::PointerMoved(away)], t + 0.05);
    t += 0.05;
    assert!(!card_visible(&ctx));

    // 3. クリックで固定: 同じ内容 (基礎値・合計・首都) で、ヒントは消える。ポインタを動かしても残る。
    tap(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    assert!(fx.app.inspect.is_open());
    let pinned = hover_at(&ctx, &mut fx.app, DESKTOP, away, &mut t);
    assert!(card_visible(&ctx), "固定したカードはポインタを外しても残る");
    for needle in ["基礎値", "合計", "首都"] {
        assert!(pinned.contains(needle), "固定したカードにも `{needle}`:\n{pinned}");
    }
    assert!(!pinned.contains(inspect::PREVIEW_HINT), "固定したらヒントは消える");

    // 4. 閉じた直後に同じ入口へホバーしたままでも、すぐには再プレビューしない。
    let tap_close = Pos2::new(card_rect(&ctx).right() - 12.0, card_rect(&ctx).top() + 16.0);
    tap(&ctx, &mut fx.app, DESKTOP, tap_close, &mut t);
    assert!(!fx.app.inspect.is_open());
    hover_at(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    assert!(card_visible(&ctx), "ポインタが入口へ戻ればまたプレビューできる");
}

#[test]
fn tapping_an_entry_twice_without_moving_does_not_flash_a_preview() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("inspect_noflash", Data::Tagged);
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    t += 0.05;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    let r1 = ctx.memory(|m| m.area_rect(hud::tl_row1_id())).expect("row1");
    let supply = Pos2::new(r1.left() + 20.0, r1.center().y);
    tap(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    assert!(fx.app.inspect.is_open());
    tap(&ctx, &mut fx.app, DESKTOP, supply, &mut t);
    assert!(!fx.app.inspect.is_open());
    assert!(!card_visible(&ctx), "閉じたあと、ポインタが乗ったままでもプレビューは出ない");
}

#[test]
fn tapping_a_modifier_row_switches_the_page_inside_the_same_card_and_the_back_button_returns() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("inspect_pages", Data::Tagged);
    let ejp = realm(&fx.app, "EJP");
    let hash = fx.app.world.state_hash();
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    fx.app.inspect.pin(InspectPage::Breakdown(BreakdownState::new(BreakdownTarget::income(ejp, ResourceId::MAIN))));
    let first = card_rect(&ctx_after(&ctx, &mut fx.app, &mut t)).min;

    // 修正値の行 (`capital` = 首都の加算) をタップ → 同じ枠で出どころのページへ (新しい窓は開かない)。
    let name = find_text(&ctx, &mut fx.app, DESKTOP, "capital", &mut t);
    tap(&ctx, &mut fx.app, DESKTOP, name, &mut t);
    assert_eq!(fx.app.inspect.depth(), 2, "1 ページ進む");
    assert!(matches!(fx.app.inspect.current(), Some(InspectPage::Source { .. })));
    assert_eq!(card_rect(&ctx).min, first, "同じ枠のまま (位置が動かない)");
    let screen = texts_of(frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t + 0.05));
    for needle in ["出どころ", "（首都）", "その陣営に効きます"] {
        assert!(screen.contains(needle), "出どころのページに `{needle}`:\n{screen}");
    }
    assert!(!screen.contains(inspect::PREVIEW_HINT));

    // ← で戻る。
    let card = card_rect(&ctx);
    tap(&ctx, &mut fx.app, DESKTOP, Pos2::new(card.left() + 2.0 + 16.0, card.top() + 2.0 + 16.0), &mut t);
    assert_eq!(fx.app.inspect.depth(), 1);
    assert!(matches!(fx.app.inspect.current(), Some(InspectPage::Breakdown(_))));
    // 出どころのページを開き直して、× で全体を閉じる (履歴ごと閉じる)。
    let name = find_text(&ctx, &mut fx.app, DESKTOP, "capital", &mut t);
    tap(&ctx, &mut fx.app, DESKTOP, name, &mut t);
    assert_eq!(fx.app.inspect.depth(), 2);
    let card = card_rect(&ctx);
    tap(&ctx, &mut fx.app, DESKTOP, Pos2::new(card.right() - 12.0, card.top() + 16.0), &mut t);
    assert!(!fx.app.inspect.is_open(), "× で履歴ごと閉じる");
    assert_eq!(fx.app.world.state_hash(), hash, "ページを辿っても World は変わらない");
}

/// 文字が `needle` とぴったり一致する最初の文字列の中心。
fn find_exact(ctx: &egui::Context, app: &mut GsgApp, size: egui::Vec2, needle: &str, t: &mut f64) -> Pos2 {
    *t += 0.05;
    let texts = frame_sized(ctx, app, size, vec![], *t);
    texts
        .iter()
        .find(|(s, _)| s == needle)
        .map(|(_, r)| r.center())
        .unwrap_or_else(|| panic!("`{needle}` の文字が画面にない:\n{}", texts.iter().map(|(s, _)| s.as_str()).filter(|s| s.chars().count() > 1).collect::<Vec<_>>().join(" | ")))
}

fn ctx_after(ctx: &egui::Context, app: &mut GsgApp, t: &mut f64) -> egui::Context {
    for _ in 0..2 {
        *t += 0.05;
        frame_sized(ctx, app, DESKTOP, vec![], *t);
    }
    ctx.clone()
}

#[test]
fn the_history_never_holds_more_than_three_pages_and_the_effect_rows_lead_to_other_numbers() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("inspect_history", Data::Tagged);
    let (ejp, cjp) = (realm(&fx.app, "EJP"), realm(&fx.app, "CJP"));
    let mut t = 1.0;
    frame_sized(&ctx, &mut fx.app, DESKTOP, vec![], t);
    // 首都を奪われると `capital_lost` (攻撃と防御の両方に効く) が付く。
    fall_of(&mut fx.app, fx.cap, "CJP");
    let _ = cjp;
    // 首都陥落のトーストが行に重ならないよう消しておく。
    fx.app.toast = None;
    fx.app.toast_pending = None;
    fx.app.inspect.pin(InspectPage::Breakdown(BreakdownState::new(BreakdownTarget::of(ejp, ModifierKind::UnitAttack))));
    ctx_after(&ctx, &mut fx.app, &mut t);
    // 攻撃の内訳 → capital_lost のページ → 防御の内訳 → capital_lost のページ → …… と辿る。
    for expected in [2usize, 3, 3, 3] {
        let pos = if fx.app.inspect.depth() % 2 == 1 {
            find_exact(&ctx, &mut fx.app, DESKTOP, "capital_lost", &mut t)
        } else {
            // 出どころのページ: 現在の数値でない方の効果の行 (攻撃 ↔ 防御)。
            let other = match fx.app.inspect.current() {
                Some(InspectPage::Source { state, .. }) if state.target.kind == ModifierKind::UnitAttack => "防御",
                _ => "攻撃",
            };
            find_exact(&ctx, &mut fx.app, DESKTOP, other, &mut t)
        };
        tap(&ctx, &mut fx.app, DESKTOP, pos, &mut t);
        assert_eq!(fx.app.inspect.depth(), expected, "履歴は最大 {} ページ", inspect::MAX_PAGES);
    }
    assert!(fx.app.inspect.can_back());
    // 戻るたびに 1 ページずつ減り、最後の 1 ページで ← は消える。
    for want in [2usize, 1] {
        let card = card_rect(&ctx);
        tap(&ctx, &mut fx.app, DESKTOP, Pos2::new(card.left() + 18.0, card.top() + 18.0), &mut t);
        assert_eq!(fx.app.inspect.depth(), want);
    }
    assert!(!fx.app.inspect.can_back());
}

#[test]
fn the_pinned_card_sits_beside_the_open_popups_on_desktop_and_closes_them_in_the_compact_layout() {
    let ctx = egui::Context::default();
    crate::ui::theme::apply(&ctx);
    let mut fx = fixture("inspect_beside", Data::Tagged);
    let ejp = realm(&fx.app, "EJP");
    let mut t = 1.0;
    // 幅 900 (縦が長いので圧縮ではない) だと中央のカードが外交の窓に重なるので、右へ寄る。
    let size = egui::vec2(1000.0, 600.0);
    assert!(!theme::is_compact(size));
    frame_sized(&ctx, &mut fx.app, size, vec![], t);
    fx.app.diplomacy_nav.open(crate::ui::nation_view::DipPage::List);
    fx.app.inspect.pin(InspectPage::Breakdown(BreakdownState::new(BreakdownTarget::income(ejp, ResourceId::MAIN))));
    for _ in 0..3 {
        t += 0.05;
        frame_sized(&ctx, &mut fx.app, size, vec![], t);
    }
    let dip = ctx.memory(|m| m.area_rect(hud::diplomacy_popup_id())).expect("diplomacy");
    let card = card_rect(&ctx);
    assert!(card.left() >= dip.right(), "カード {card:?} は外交の窓 {dip:?} の右");
    assert!(card.right() <= size.x + 0.5, "画面内: {card:?}");
    assert!(fx.app.diplomacy_nav.is_open() && fx.app.inspect.is_open(), "広い画面では並べて出す");
}
