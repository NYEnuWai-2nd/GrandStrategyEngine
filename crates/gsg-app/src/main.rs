//! GrandStrategyEngine アプリケーション。
//!
//! eframe (wgpu バックエンド) 上で、CentralPanel にカスタム WGSL パイプラインでマップを描き、
//! その上に egui の HUD / コンソールを重ねる。

mod camera;
mod render;
mod ui;

use std::path::{Path, PathBuf};

use eframe::egui;
use gsg_core::{Command, MapMode, ProvinceId, World};

use camera::Camera2D;
use render::GpuStats;
use ui::console::{Console, LogKind};
use ui::hud::{self, HudAction, TopBarState};

/// アセットディレクトリとして妥当か (必須データファイルの存在で判定)。
fn looks_like_assets_dir(dir: &Path) -> bool {
    dir.join("data").join("countries.json").is_file()
}

/// CLI 引数から `--assets <dir>` / `--assets=<dir>` を取り出す。
fn parse_assets_arg(args: &[String]) -> Option<PathBuf> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--assets" {
            return it.next().map(PathBuf::from);
        }
        if let Some(v) = a.strip_prefix("--assets=") {
            return Some(PathBuf::from(v));
        }
    }
    None
}

/// アセットディレクトリを探索する。
///
/// 優先順: CLI `--assets` → `<cwd>/assets` → `<cwd>/../../assets` (crates/gsg-app から実行時)
/// → 実行ファイルの祖先ディレクトリの `assets`。
fn find_assets_dir(cli: Option<&Path>, cwd: &Path, exe: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(dir) = cli {
        return if looks_like_assets_dir(dir) {
            Ok(dir.to_path_buf())
        } else {
            Err(format!(
                "--assets で指定されたディレクトリ `{}` に data/countries.json がありません",
                dir.display()
            ))
        };
    }
    let mut candidates = vec![cwd.join("assets"), cwd.join("..").join("..").join("assets")];
    if let Some(exe) = exe {
        candidates.extend(exe.ancestors().skip(1).take(5).map(|d| d.join("assets")));
    }
    candidates
        .iter()
        .find(|d| looks_like_assets_dir(d))
        .cloned()
        .ok_or_else(|| {
            let tried: Vec<String> = candidates.iter().map(|d| d.display().to_string()).collect();
            format!(
                "assets ディレクトリが見つかりません (--assets <dir> で指定可能)。探索先: {}",
                tried.join(", ")
            )
        })
}

struct GsgApp {
    world: World,
    assets_dir: Option<PathBuf>,
    camera: Camera2D,
    console: Console,
    hovered: ProvinceId,
    selected: ProvinceId,
    gpu_stats: GpuStats,
    gpu_ready: bool,
}

impl GsgApp {
    fn new(cc: &eframe::CreationContext<'_>, assets: Result<PathBuf, String>) -> Self {
        // ホワイトベースのライトテーマを適用 (OS のダークモード設定に左右されない)。
        cc.egui_ctx.set_theme(egui::Theme::Light);
        let mut visuals = egui::Visuals::light();
        visuals.panel_fill = egui::Color32::from_rgb(248, 250, 252);
        visuals.window_fill = egui::Color32::from_rgb(255, 255, 255);
        visuals.extreme_bg_color = egui::Color32::from_rgb(243, 246, 250);
        cc.egui_ctx.set_visuals(visuals);

        let mut console = Console::default();
        match ui::install_japanese_fonts(&cc.egui_ctx) {
            Some(p) => console.push(LogKind::Info, format!("日本語フォント: {}", p.display())),
            None => console.push(LogKind::Error, "日本語フォントが見つかりません (文字化けの可能性)"),
        }

        let gpu_ready = match &cc.wgpu_render_state {
            Some(rs) => {
                render::init(rs);
                console.push(
                    LogKind::Info,
                    format!(
                        "wgpu: {:?} / ターゲット {:?}",
                        rs.adapter.get_info().backend,
                        rs.target_format
                    ),
                );
                true
            }
            None => {
                console.push(LogKind::Error, "wgpu レンダーステートがありません。マップを描画できません");
                false
            }
        };

        let (world, assets_dir) = match assets {
            Ok(dir) => match gsg_core::load_from_dir(&dir) {
                Ok(w) => {
                    console.push(
                        LogKind::Success,
                        format!(
                            "読み込み完了: {} ({}×{}, 国 {}, ステート {}, プロヴィンス {})",
                            dir.display(),
                            w.map_width,
                            w.map_height,
                            w.countries.len() - 1,
                            w.states.len() - 1,
                            w.provinces.len() - 1
                        ),
                    );
                    (w, Some(dir))
                }
                Err(e) => {
                    console.push(LogKind::Error, format!("読み込み失敗: {e}"));
                    console.push(LogKind::Info, "データを修正して `reload` を実行してください");
                    console.set_open(&cc.egui_ctx, true);
                    (World::empty([24, 48, 84]), Some(dir))
                }
            },
            Err(msg) => {
                console.push(LogKind::Error, msg);
                console.set_open(&cc.egui_ctx, true);
                (World::empty([24, 48, 84]), None)
            }
        };

        let mut camera = Camera2D::default();
        camera.set_wrap(world.wrap_x, world.wrap_y);

        Self {
            world,
            assets_dir,
            camera,
            console,
            hovered: ProvinceId(0),
            selected: ProvinceId(0),
            gpu_stats: GpuStats::default(),
            gpu_ready,
        }
    }

    fn map_size(&self) -> (u32, u32) {
        (self.world.map_width.max(1), self.world.map_height.max(1))
    }

    /// コマンド実行 (HUD ボタン / ショートカット共通)。結果はコンソールへログ。
    fn run_line(&mut self, line: &str) {
        let outcome = self
            .console
            .submit(line, &mut self.world, self.assets_dir.as_deref(), self.selected);
        if outcome.reloaded {
            self.validate_ids();
        }
    }

    fn set_map_mode(&mut self, mode: MapMode) {
        if self.world.map_mode == mode {
            return;
        }
        match self.world.apply_command(Command::SetMapMode(mode), None) {
            Ok(r) => self.console.push(LogKind::Success, r.message),
            Err(e) => self.console.push(LogKind::Error, e.to_string()),
        }
    }

    /// reload 後に存在しなくなった ID を解除し、マップのラップ設定も同期する。
    fn validate_ids(&mut self) {
        self.camera.set_wrap(self.world.wrap_x, self.world.wrap_y);
        if self.world.province(self.selected).is_none() {
            self.selected = ProvinceId(0);
        }
        if self.world.province(self.hovered).is_none() {
            self.hovered = ProvinceId(0);
        }
    }

    /// マップ非フォーカス時のキーボードショートカット。
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // コンソール入力欄などがキーボードを使っている間は一切反応しない。
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (k1, k2, k3, reset) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Num1),
                i.key_pressed(egui::Key::Num2),
                i.key_pressed(egui::Key::Num3),
                i.key_pressed(egui::Key::Home) || i.key_pressed(egui::Key::R),
            )
        });
        if k1 {
            self.set_map_mode(MapMode::Country);
        }
        if k2 {
            self.set_map_mode(MapMode::State);
        }
        if k3 {
            self.set_map_mode(MapMode::Province);
        }
        if reset {
            self.camera.reset();
        }
    }

    /// CentralPanel: マップ描画と、マップに対するポインタ操作。
    fn map_panel(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::NONE.fill(egui::Color32::from_rgb(236, 241, 246));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let rect = ui.max_rect();
            // FOCUSABLE を含めない: マップをクリックしてもキーボードフォーカスを奪わない。
            let response = ui.allocate_rect(rect, egui::Sense::CLICK | egui::Sense::DRAG);
            let ctx = ui.ctx().clone();
            let map_size = self.map_size();
            let has_map = self.world.map_width > 0 && self.world.map_height > 0;

            // ---- 入力ガード ----
            // `response.hovered()` は手前のウィンドウ (コンソール) や選択パネル・上部バーに
            // 覆われていると false になる。
            // なお `ctx.egui_wants_pointer_input()` は CentralPanel 自身へのホバーでも true に
            // なってしまうため使わず、他ウィジェットの操作中のみ除外する。
            let other_widget_using_pointer = ctx.egui_is_using_pointer() && !response.dragged();
            let pointer_on_map = response.hovered() && !other_widget_using_pointer;

            // ドラッグパン (マップ上で開始したドラッグのみ)。
            if response.dragged() {
                let delta = response.drag_delta();
                if delta != egui::Vec2::ZERO {
                    self.camera.pan_by_screen_delta(delta, rect.size(), map_size);
                }
            }

            // カーソル中心ズーム (ホイール / ピンチ / Ctrl+ホイール)。
            if pointer_on_map {
                if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                    let (scroll, zoom_delta) =
                        ctx.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
                    let factor = (scroll * 0.0025).exp() * zoom_delta;
                    if (factor - 1.0).abs() > 1e-6 {
                        self.camera.zoom_at(factor, pos, rect, map_size);
                    }
                }
            }

            // ホバーピック。
            self.hovered = ProvinceId(0);
            let hover_pos = if pointer_on_map && !response.dragged() && has_map {
                ctx.input(|i| i.pointer.hover_pos())
            } else {
                None
            };
            if let Some(pos) = hover_pos {
                let uv = self.camera.screen_to_uv(pos, rect, map_size);
                self.hovered = self.world.pick_province_uv(uv[0], uv[1]);
            }

            // クリック選択 (海域クリックで解除)。
            if response.clicked() && has_map {
                if let Some(pos) = response.interact_pointer_pos() {
                    let uv = self.camera.screen_to_uv(pos, rect, map_size);
                    self.selected = self.world.pick_province_uv(uv[0], uv[1]);
                }
            }

            if self.gpu_ready && has_map {
                let uniforms = render::MapUniforms::new(
                    &self.camera,
                    rect.size(),
                    map_size,
                    self.hovered.0,
                    self.selected.0,
                );
                render::paint_map(ui.painter(), rect, uniforms);
            } else {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "マップが読み込まれていません — コンソール (F1) を確認してください",
                    egui::FontId::proportional(18.0),
                    egui::Color32::from_gray(70),
                );
            }

            if let Some(pos) = hover_pos {
                hud::hover_tooltip(&ctx, &self.world, self.hovered, pos);
            }
        });
    }
}

impl eframe::App for GsgApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // 1. コンソール開閉キー (TextEdit がキーを読む前に処理)。
        self.console.handle_toggle_keys(&ctx);

        // 2. 上部バー。
        let actions = hud::top_bar(
            ui,
            &TopBarState {
                map_mode: self.world.map_mode,
                console_open: self.console.open,
                zoom: self.camera.zoom,
                stats: self.gpu_stats,
            },
        );
        for action in actions {
            match action {
                HudAction::SetMapMode(mode) => self.set_map_mode(mode),
                HudAction::ToggleConsole => self.console.toggle(&ctx),
                HudAction::Reload => self.run_line("reload"),
                HudAction::ResetCamera => self.camera.reset(),
            }
        }

        // 3. オーバーレイ (コンソール・選択パネル)。CentralPanel より先に登録しても
        //    レイヤー順で手前に描かれ、ヒットテストでもマップより優先される。
        let outcome = self.console.show(
            &ctx,
            &mut self.world,
            self.assets_dir.as_deref(),
            self.selected,
        );
        if outcome.reloaded {
            self.validate_ids();
        }
        if hud::selection_panel(&ctx, &self.world, self.selected) {
            self.selected = ProvinceId(0);
        }

        // 4. ショートカット (コンソール非フォーカス時のみ)。
        self.handle_shortcuts(&ctx);

        // 5. マップ。
        self.map_panel(ui);

        // 6. このフレームで発生した変更を GPU へ (dirty のときのみ)。
        //    write_texture はこのフレームの egui 描画 submit より前に反映される。
        if let Some(rs) = frame.wgpu_render_state() {
            self.gpu_stats = render::sync_world(rs, &mut self.world);
        }
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let exe = std::env::current_exe().ok();
    let assets = find_assets_dir(parse_assets_arg(&args).as_deref(), &cwd, exe.as_deref());

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("GrandStrategyEngine")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([640.0, 400.0]),
        renderer: eframe::Renderer::Wgpu,
        multisampling: 1,
        depth_buffer: 0,
        ..Default::default()
    };
    eframe::run_native(
        "GrandStrategyEngine",
        options,
        Box::new(move |cc| Ok(Box::new(GsgApp::new(cc, assets)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_assets_flag() {
        let a = |v: &[&str]| parse_assets_arg(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["--assets", "x/y"]), Some(PathBuf::from("x/y")));
        assert_eq!(a(&["--foo", "--assets=z"]), Some(PathBuf::from("z")));
        assert_eq!(a(&["--assets"]), None);
        assert_eq!(a(&[]), None);
    }

    #[test]
    fn finds_assets_dir_in_order() {
        let root = std::env::temp_dir().join(format!("gsg_app_assets_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let nested = root.join("crates").join("gsg-app");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(root.join("assets").join("data")).unwrap();
        std::fs::write(root.join("assets").join("data").join("countries.json"), "[]").unwrap();

        // ../../assets からの発見
        let found = find_assets_dir(None, &nested, None).unwrap();
        assert!(looks_like_assets_dir(&found));
        // ./assets からの発見
        assert_eq!(find_assets_dir(None, &root, None).unwrap(), root.join("assets"));
        // CLI 指定が最優先、無効なら明示エラー
        assert_eq!(
            find_assets_dir(Some(&root.join("assets")), &nested, None).unwrap(),
            root.join("assets")
        );
        assert!(find_assets_dir(Some(&root.join("nope")), &root, None).is_err());
        assert!(find_assets_dir(None, &root.join("crates"), None).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    fn make_test_app() -> GsgApp {
        let mut world = World::empty([18, 38, 64]);
        world.map_width = 4;
        world.map_height = 4;
        world.id_grid = vec![1; 16];
        world.provinces.push(gsg_core::Province {
            id: ProvinceId(1),
            name: "テスト県".into(),
            rgb: [200, 100, 50],
            state_id: gsg_core::StateId(0),
            controller: gsg_core::CountryId(0),
        });
        GsgApp {
            world,
            assets_dir: None,
            camera: Camera2D::default(),
            console: Console::default(),
            hovered: ProvinceId(0),
            selected: ProvinceId(0),
            gpu_stats: GpuStats::default(),
            gpu_ready: false,
        }
    }

    fn run_frame(ctx: &egui::Context, app: &mut GsgApp, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let ctx = ui.ctx().clone();
            app.console.handle_toggle_keys(&ctx);
            let _ = hud::top_bar(
                ui,
                &TopBarState {
                    map_mode: app.world.map_mode,
                    console_open: app.console.open,
                    zoom: app.camera.zoom,
                    stats: app.gpu_stats,
                },
            );
            let _ = app.console.show(&ctx, &mut app.world, None, app.selected);
            app.map_panel(ui);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn mouse_wheel_zooms_map_and_hovers_province() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        let map_pos = egui::pos2(640.0, 400.0);

        // 1フレーム目でパネル領域とヒットテスト用レイヤー順を確立し、2フレーム目でホバー確認。
        run_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(map_pos)]);
        run_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(map_pos)]);
        assert_eq!(app.hovered, ProvinceId(1), "マップ上でホバーピックできること");

        // マップ上でホイール上回転 → ズーム拡大。
        let before = app.camera.zoom;
        run_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(map_pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 120.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                    source: egui::MouseWheelSource::Wheel,
                },
            ],
        );
        assert!(
            app.camera.zoom > before,
            "マップ上のマウスホイールでズーム拡大されるべき (before={before}, after={})",
            app.camera.zoom
        );

        // マップ上でホイール下回転 → ズーム縮小。
        let zoomed_in = app.camera.zoom;
        run_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(map_pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -240.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                    source: egui::MouseWheelSource::Wheel,
                },
            ],
        );
        assert!(
            app.camera.zoom < zoomed_in,
            "マップ上のマウスホイール下でズーム縮小されるべき (before={zoomed_in}, after={})",
            app.camera.zoom
        );
    }

    #[test]
    fn mouse_wheel_over_console_does_not_zoom_map() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        app.console.set_open(&ctx, true);

        // 1フレーム目でコンソールウィンドウ(左下 12..692, 460..760)の配置を確定。
        let over_console = egui::pos2(200.0, 600.0);
        run_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(over_console)]);
        run_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(over_console)]);

        let before = app.camera.zoom;
        run_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(over_console),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, 120.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                    source: egui::MouseWheelSource::Wheel,
                },
            ],
        );
        assert_eq!(
            app.camera.zoom, before,
            "コンソール上のホイール操作で背後マップがズームしてはいけない"
        );
        assert_eq!(
            app.hovered,
            ProvinceId(0),
            "コンソール上では背後マップがホバーされてはいけない"
        );
    }
}
