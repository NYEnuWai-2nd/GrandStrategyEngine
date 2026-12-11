//! GrandStrategyEngine アプリケーション。
//!
//! eframe (wgpu バックエンド) 上で、CentralPanel にカスタム WGSL パイプラインでマップを描き、
//! その上に egui の HUD / コンソールを重ねる。

mod camera;
mod render;
mod ui;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use gsg_core::clock::{MAX_SPEED, MIN_SPEED};
use gsg_core::{Command, MapMode, PathResult, Pathfinder, ProvinceId, TickUnit, World};

use camera::Camera2D;
use render::GpuStats;
use ui::console::{Console, LogKind, PathOverlayCmd, SubmitOutcome};
use ui::hud::{self, HudAction, OverlayView, TopBarState};

// ---------------------------------------------------------------------------
// 時間駆動 (dt アキュムレータ)
// ---------------------------------------------------------------------------

/// フレーム経過時間のクランプ (ウィンドウ移動・スリープ復帰時のスパイク防止)。
const MAX_FRAME_DT_SECS: f64 = 0.25;
/// 1 フレームで進める最大ティック数。超過分は破棄して UI フリーズ / Spiral of Death を防ぐ。
const MAX_TICKS_PER_FRAME: u32 = 16;

/// 速度 (`1..=5`) ごとの目標ティックレート (ティック/秒)。範囲外の速度はクランプする。
fn ticks_per_sec(unit: TickUnit, speed: u8) -> f64 {
    let i = usize::from(speed.clamp(MIN_SPEED, MAX_SPEED) - MIN_SPEED);
    match unit {
        // 1 日 = 24 ティック: 6 秒/日, 2 秒/日, 1 秒/日, 3 日/秒, 10 日/秒
        TickUnit::Hour => [4.0, 12.0, 24.0, 72.0, 240.0][i],
        TickUnit::Day => [1.0, 3.0, 6.0, 15.0, 30.0][i],
    }
}

/// 実時間 → ゲームティック変換。`gsg-core` は `Instant` を持たないのでアプリ側で保持する。
#[derive(Clone, Debug, Default)]
struct TickDriver {
    last: Option<Instant>,
    /// 未消化ティック (小数含む)。
    accumulator: f64,
}

impl TickDriver {
    /// このフレームで進めるべきティック数を返す。
    ///
    /// - 一時停止中は状態をリセットして 0。
    /// - 再生開始直後のフレームは基準時刻の記録のみ (停止中の待ち時間を加算しない)。
    /// - `MAX_TICKS_PER_FRAME` を超える分は破棄する (端数も捨てる)。
    fn step(&mut self, now: Instant, paused: bool, rate: f64) -> u32 {
        if paused {
            self.last = None;
            self.accumulator = 0.0;
            return 0;
        }
        let Some(prev) = self.last.replace(now) else {
            return 0;
        };
        let dt = now.saturating_duration_since(prev).as_secs_f64().min(MAX_FRAME_DT_SECS);
        self.accumulator += dt * rate.max(0.0);
        let raw = self.accumulator.floor();
        if raw < 1.0 {
            0
        } else if raw <= f64::from(MAX_TICKS_PER_FRAME) {
            self.accumulator -= raw;
            raw as u32
        } else {
            self.accumulator = 0.0;
            MAX_TICKS_PER_FRAME
        }
    }
}

// ---------------------------------------------------------------------------
// 経路オーバーレイ
// ---------------------------------------------------------------------------

/// 保持中の経路要求と最新の探索結果。領土変更時は同条件で自動再計算する。
#[derive(Clone, Debug, PartialEq, Eq)]
struct ActivePathOverlay {
    from: ProvinceId,
    to: ProvinceId,
    same_owner: bool,
    /// `None` = 現状では到達不可 (要求は保持し、領土変更で再び到達可能になれば復活する)。
    result: Option<PathResult>,
}

/// 経路探索を実行する。`same_owner` は始点の実効支配国 (`controller`) 一致のみ通行可。
fn compute_path(
    pathfinder: &mut Pathfinder,
    world: &World,
    from: ProvinceId,
    to: ProvinceId,
    same_owner: bool,
) -> (Option<PathResult>, Duration) {
    let started = Instant::now();
    let graph = world.adjacency();
    let result = if same_owner {
        let start_controller = world.province(from).map(|p| p.controller);
        pathfinder.find_path(graph, from, to, |p| {
            world.province(p).is_some_and(|q| Some(q.controller) == start_controller)
        })
    } else {
        pathfinder.find_path(graph, from, to, |_| true)
    };
    (result, started.elapsed())
}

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
    tick_driver: TickDriver,
    pathfinder: Pathfinder,
    show_adjacency_overlay: bool,
    active_path: Option<ActivePathOverlay>,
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
            tick_driver: TickDriver::default(),
            pathfinder: Pathfinder::new(),
            show_adjacency_overlay: false,
            active_path: None,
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
        self.handle_submit_outcome(outcome);
    }

    /// コンソール実行結果の後処理 (ID 再検証・経路探索・経路の自動再計算)。
    fn handle_submit_outcome(&mut self, outcome: SubmitOutcome) {
        if outcome.reloaded {
            self.validate_ids();
        }
        match outcome.path_cmd {
            Some(PathOverlayCmd::Find { from, to, same_owner }) => {
                self.find_and_show_path(from, to, same_owner);
            }
            Some(PathOverlayCmd::Clear) => {
                let had = self.active_path.take().is_some();
                self.console.push(
                    LogKind::Success,
                    if had { "経路表示を消去しました" } else { "表示中の経路はありません" },
                );
            }
            None => {}
        }
        if outcome.territory_changed {
            self.recompute_active_path();
        }
    }

    fn find_and_show_path(&mut self, from: ProvinceId, to: ProvinceId, same_owner: bool) {
        let (result, elapsed) = compute_path(&mut self.pathfinder, &self.world, from, to, same_owner);
        let cond = if same_owner { " [same_owner]" } else { "" };
        match &result {
            Some(r) => self.console.push(
                LogKind::Success,
                format!(
                    "経路 {from} → {to}{cond}: 通過 {} プロヴィンス / 総コスト {} / 計算 {} µs",
                    r.provinces.len(),
                    r.total_cost,
                    elapsed.as_micros()
                ),
            ),
            None => self.console.push(
                LogKind::Error,
                format!("経路 {from} → {to}{cond}: 到達できません (計算 {} µs)", elapsed.as_micros()),
            ),
        }
        self.active_path = Some(ActivePathOverlay {
            from,
            to,
            same_owner,
            result,
        });
    }

    /// 領土変更 (setowner / setcontroller / annex / reload) 後に保持中の経路を同条件で再計算する。
    fn recompute_active_path(&mut self) {
        let Some(active) = self.active_path.as_mut() else {
            return;
        };
        let (result, elapsed) =
            compute_path(&mut self.pathfinder, &self.world, active.from, active.to, active.same_owner);
        if result == active.result {
            return;
        }
        let msg = match &result {
            Some(r) => format!(
                "経路を再計算: {} → {} 通過 {} プロヴィンス / 総コスト {} / 計算 {} µs",
                active.from,
                active.to,
                r.provinces.len(),
                r.total_cost,
                elapsed.as_micros()
            ),
            None => format!("経路を再計算: {} → {} は到達できなくなりました", active.from, active.to),
        };
        active.result = result;
        self.console.push(LogKind::Info, msg);
    }

    /// 時間系コマンド (HUD ボタン / ショートカット)。成功時はログを出さない。
    fn apply_clock_command(&mut self, cmd: Command) {
        if let Err(e) = self.world.apply_command(cmd, None) {
            self.console.push(LogKind::Error, e.to_string());
        }
    }

    fn change_speed(&mut self, delta: i8) {
        let current = self.world.clock().speed;
        let next = current.saturating_add_signed(delta).clamp(MIN_SPEED, MAX_SPEED);
        if next != current {
            self.apply_clock_command(Command::SetSpeed(next));
        }
    }

    /// 実時間に応じてティックを進める (自動進行はコンソールへログしない)。
    fn step_clock(&mut self, now: Instant) {
        let clock = self.world.clock();
        let rate = ticks_per_sec(clock.tick_unit, clock.speed);
        let ticks = self.tick_driver.step(now, clock.paused, rate);
        if ticks > 0 {
            self.apply_clock_command(Command::AdvanceTicks(ticks));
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
        let space = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
        // `+` / `-` は配列非依存に検出する (JIS: Shift+; / US: Shift+= / テンキー)。
        // 同一押下で Key と Text の両方が来ても 1 フレーム 1 段階だけ変える。
        let (plus, minus) = ctx.input(|i| {
            let text = |s: &str| i.events.iter().any(|e| matches!(e, egui::Event::Text(t) if t == s));
            (
                i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals) || text("+"),
                i.key_pressed(egui::Key::Minus) || text("-"),
            )
        });
        if space {
            self.apply_clock_command(Command::TogglePause);
        }
        if plus && !minus {
            self.change_speed(1);
        } else if minus && !plus {
            self.change_speed(-1);
        }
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

            // オーバーレイ線分: マップの上・ウィンドウ類の下。マップ矩形でクリップする。
            if has_map {
                self.paint_overlays(&ui.painter().with_clip_rect(rect), rect, map_size);
            }

            if let Some(pos) = hover_pos {
                hud::hover_tooltip(&ctx, &self.world, self.hovered, pos);
            }
        });
    }
}

impl GsgApp {
    /// 隣接線・経路のオーバーレイ描画。
    fn paint_overlays(&self, painter: &egui::Painter, rect: egui::Rect, map_size: (u32, u32)) {
        let view = OverlayView {
            camera: &self.camera,
            rect,
            map_size,
        };
        if self.show_adjacency_overlay {
            hud::draw_adjacency_overlay(painter, &view, &self.world, self.selected);
        }
        if let Some(result) = self.active_path.as_ref().and_then(|a| a.result.as_ref()) {
            hud::draw_path_overlay(painter, &view, &self.world, result);
        }
    }

    fn top_bar_state(&self) -> TopBarState {
        let clock = self.world.clock();
        TopBarState {
            map_mode: self.world.map_mode,
            console_open: self.console.open,
            zoom: self.camera.zoom,
            stats: self.gpu_stats,
            datetime_text: clock.format_datetime(),
            paused: clock.paused,
            speed: clock.speed,
            show_adjacency: self.show_adjacency_overlay,
        }
    }

    /// 1 フレーム分の UI・入力・時間進行 (GPU 同期以外)。テストからも直接呼ぶ。
    fn update_frame(&mut self, ui: &mut egui::Ui, now: Instant) {
        let ctx = ui.ctx().clone();

        // 1. コンソール開閉キー (TextEdit がキーを読む前に処理)。
        self.console.handle_toggle_keys(&ctx);

        // 2. 上部バー。
        let actions = hud::top_bar(ui, &self.top_bar_state());
        for action in actions {
            match action {
                HudAction::SetMapMode(mode) => self.set_map_mode(mode),
                HudAction::ToggleConsole => self.console.toggle(&ctx),
                HudAction::Reload => self.run_line("reload"),
                HudAction::ResetCamera => self.camera.reset(),
                HudAction::TogglePause => self.apply_clock_command(Command::TogglePause),
                HudAction::SetSpeed(speed) => self.apply_clock_command(Command::SetSpeed(speed)),
                HudAction::ToggleAdjacencyOverlay => {
                    self.show_adjacency_overlay = !self.show_adjacency_overlay;
                }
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
        self.handle_submit_outcome(outcome);
        if hud::selection_panel(&ctx, &self.world, self.selected) {
            self.selected = ProvinceId(0);
        }

        // 4. ショートカット (コンソール非フォーカス時のみ)。
        self.handle_shortcuts(&ctx);

        // 5. 時間進行 (一時停止切替の反映後)。
        self.step_clock(now);

        // 6. マップ。
        self.map_panel(ui);

        // 7. 再生中のみ連続再描画。一時停止中は入力イベントが来るまでアイドル。
        if !self.world.clock().paused {
            ctx.request_repaint();
        }
    }
}

impl eframe::App for GsgApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.update_frame(ui, Instant::now());

        // このフレームで発生した変更を GPU へ (dirty のときのみ)。
        // write_texture はこのフレームの egui 描画 submit より前に反映される。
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
            tick_driver: TickDriver::default(),
            pathfinder: Pathfinder::new(),
            show_adjacency_overlay: false,
            active_path: None,
        }
    }

    /// 実アプリと同じ `update_frame` を 1 フレーム回す (GPU 同期のみ省略)。
    fn run_frame_at(ctx: &egui::Context, app: &mut GsgApp, events: Vec<egui::Event>, now: Instant) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.update_frame(ui, now));
        out.textures_delta.clear();
    }

    fn run_frame(ctx: &egui::Context, app: &mut GsgApp, events: Vec<egui::Event>) {
        run_frame_at(ctx, app, events, Instant::now());
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn text(t: &str) -> egui::Event {
        egui::Event::Text(t.into())
    }

    // ---- 時間駆動 ----

    #[test]
    fn tick_rates_increase_with_speed_and_clamp() {
        for unit in [TickUnit::Hour, TickUnit::Day] {
            let rates: Vec<f64> = (1..=5).map(|s| ticks_per_sec(unit, s)).collect();
            assert!(rates.windows(2).all(|w| w[0] < w[1]), "{unit:?}: {rates:?}");
            assert_eq!(ticks_per_sec(unit, 0), rates[0]);
            assert_eq!(ticks_per_sec(unit, 9), rates[4]);
        }
        assert_eq!(ticks_per_sec(TickUnit::Hour, 3), 24.0, "3速 = 1 秒/日");
    }

    #[test]
    fn tick_driver_accumulates_fractions_and_ignores_paused_time() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut d = TickDriver::default();
        // 一時停止中は常に 0。
        assert_eq!(d.step(ms(0), true, 24.0), 0);
        // 再生開始フレームは基準記録のみ。
        assert_eq!(d.step(ms(1000), false, 24.0), 0);
        // 100ms × 24/s = 2.4 → 2 ティック、端数 0.4 を保持。
        assert_eq!(d.step(ms(1100), false, 24.0), 2);
        assert_eq!(d.step(ms(1200), false, 24.0), 2); // 0.4 + 2.4 = 2.8
        assert_eq!(d.step(ms(1300), false, 24.0), 3); // 0.8 + 2.4 = 3.2
        // 一時停止 → 長時間待機 → 再開しても待機時間は加算されない。
        assert_eq!(d.step(ms(1400), true, 24.0), 0);
        assert_eq!(d.step(ms(60_000), false, 24.0), 0);
        assert_eq!(d.step(ms(60_100), false, 24.0), 2);
    }

    #[test]
    fn tick_driver_caps_ticks_per_frame_and_discards_excess() {
        let t0 = Instant::now();
        let mut d = TickDriver::default();
        d.step(t0, false, 240.0);
        // dt は 0.25 秒にクランプ: 0.25 × 240 = 60 > 上限 → 上限のみ進めて残りは破棄。
        assert_eq!(d.step(t0 + Duration::from_secs(5), false, 240.0), MAX_TICKS_PER_FRAME);
        assert_eq!(d.accumulator, 0.0);
        // 60fps 相当なら上限内 (16.7ms × 240 = 4 ティック)。
        let t1 = t0 + Duration::from_secs(5);
        assert_eq!(d.step(t1 + Duration::from_micros(16_667), false, 240.0), 4);
        // 低速 (1速) でスパイクしても 0.25 秒分しか進まない。
        let mut slow = TickDriver::default();
        slow.step(t0, false, 4.0);
        assert_eq!(slow.step(t0 + Duration::from_secs(30), false, 4.0), 1);
    }

    #[test]
    fn running_clock_advances_world_ticks_via_frames() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        app.world.apply_command(Command::SetPaused(false), None).unwrap();
        let t0 = Instant::now();
        run_frame_at(&ctx, &mut app, vec![], t0);
        assert_eq!(app.world.clock().tick, 0, "再生開始フレームは進まない");
        run_frame_at(&ctx, &mut app, vec![], t0 + Duration::from_millis(250));
        // 3速 (24 ティック/秒) × 0.25 秒 = 6 ティック。
        assert_eq!(app.world.clock().tick, 6);
        // 一時停止中はフレームが回っても進まない。
        app.world.apply_command(Command::SetPaused(true), None).unwrap();
        run_frame_at(&ctx, &mut app, vec![], t0 + Duration::from_millis(500));
        assert_eq!(app.world.clock().tick, 6);
    }

    // ---- ショートカット ----

    #[test]
    fn shortcuts_space_plus_minus_work_when_console_unfocused() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        run_frame(&ctx, &mut app, vec![]);
        assert!(app.world.clock().paused);
        assert_eq!(app.world.clock().speed, 3);

        run_frame(&ctx, &mut app, vec![key(egui::Key::Space)]);
        assert!(!app.world.clock().paused, "Space で再生");
        run_frame(&ctx, &mut app, vec![key(egui::Key::Space)]);
        assert!(app.world.clock().paused, "Space で一時停止");

        // テンキー / US: Key::Plus + Text("+") が同時に来ても 1 段階だけ。
        run_frame(&ctx, &mut app, vec![key(egui::Key::Plus), text("+")]);
        assert_eq!(app.world.clock().speed, 4);
        // JIS (Shift + ;): Text("+") のみ。
        run_frame(&ctx, &mut app, vec![text("+")]);
        assert_eq!(app.world.clock().speed, 5);
        // 上限でクランプ (エラーログも出さない)。
        let log_len = app.console.log_len();
        run_frame(&ctx, &mut app, vec![key(egui::Key::Equals)]);
        assert_eq!(app.world.clock().speed, 5);
        assert_eq!(app.console.log_len(), log_len);

        for expected in [4, 3, 2, 1, 1] {
            run_frame(&ctx, &mut app, vec![key(egui::Key::Minus), text("-")]);
            assert_eq!(app.world.clock().speed, expected);
        }
    }

    #[test]
    fn shortcuts_are_ignored_while_console_input_is_focused() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        app.console.set_open(&ctx, true);
        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![]);
        assert!(ctx.memory(|m| m.has_focus(Console::input_id())), "コンソール入力欄にフォーカス");

        run_frame(&ctx, &mut app, vec![key(egui::Key::Space), text(" ")]);
        run_frame(&ctx, &mut app, vec![key(egui::Key::Plus), text("+")]);
        run_frame(&ctx, &mut app, vec![key(egui::Key::Minus), text("-")]);
        assert!(app.world.clock().paused, "入力中の Space で一時停止解除してはいけない");
        assert_eq!(app.world.clock().speed, 3, "入力中の +/- で速度を変えてはいけない");
        assert_eq!(app.console.input, " +-", "文字はコンソールへ入力される");

        // コンソールを閉じれば再び効く。
        app.console.set_open(&ctx, false);
        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![key(egui::Key::Space)]);
        assert!(!app.world.clock().paused);
    }

    // ---- HUD ----

    #[test]
    fn selection_panel_is_anchored_bottom_right() {
        let ctx = egui::Context::default();
        let mut app = make_test_app();
        app.selected = ProvinceId(1);
        run_frame(&ctx, &mut app, vec![]);
        run_frame(&ctx, &mut app, vec![]);
        let rect = ctx
            .memory(|m| m.area_rect(hud::selection_panel_id()))
            .expect("選択パネルが表示されること");
        assert!((rect.right() - (1280.0 - 12.0)).abs() < 1.0, "{rect:?}");
        assert!((rect.bottom() - (800.0 - 12.0)).abs() < 1.0, "{rect:?}");
        assert!(rect.left() > 640.0, "右側に寄っていること: {rect:?}");
    }

    // ---- 経路 / 隣接 ----

    fn japan_app() -> GsgApp {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut app = make_test_app();
        app.world = gsg_core::load_from_dir(&dir).expect("assets を読み込めること");
        app.assets_dir = Some(dir);
        app
    }

    fn path_of(app: &GsgApp) -> Option<&PathResult> {
        app.active_path.as_ref().and_then(|a| a.result.as_ref())
    }

    #[test]
    fn path_command_finds_hokkaido_to_okinawa_and_clear_removes_it() {
        let mut app = japan_app();
        app.run_line("path 1 47");
        let r = path_of(&app).expect("海峡経由で北海道→沖縄へ到達");
        assert_eq!(r.provinces.first(), Some(&ProvinceId(1)));
        assert_eq!(r.provinces.last(), Some(&ProvinceId(47)));
        assert!(r.total_cost > 0);
        let last = app.console.last_log().unwrap();
        assert!(last.text.contains("µs") && last.text.contains("総コスト"), "{last:?}");

        app.run_line("path clear");
        assert!(app.active_path.is_none());
    }

    #[test]
    fn active_path_is_recomputed_after_territory_changes() {
        let mut app = japan_app();
        // 鹿児島(46) を別の国に占領させると、same_owner 経路はその県を通れない。
        app.run_line("path 40 47 same_owner");
        let before = path_of(&app).cloned();
        let kyu = app.world.province(ProvinceId(47)).unwrap().controller;
        let other = app
            .world
            .countries
            .iter()
            .map(|c| c.id)
            .find(|&c| c.0 != 0 && c != kyu)
            .unwrap();
        let other_tag = app.world.country(other).unwrap().tag.clone();
        let kyu_tag = app.world.country(kyu).unwrap().tag.clone();
        assert!(before.is_some(), "九州→沖縄は同一支配国で到達可能");

        app.run_line(&format!("setcontroller 46 {other_tag}"));
        assert!(app.active_path.is_some(), "要求自体は保持");
        assert!(path_of(&app).is_none(), "鹿児島占領で沖縄への同一支配国ルートは断たれる");

        app.run_line(&format!("setcontroller 46 {kyu_tag}"));
        assert_eq!(path_of(&app).cloned(), before, "支配回復で経路が復活");
    }

    #[test]
    fn adj_command_lists_neighbors_with_kind_and_cost() {
        let mut app = japan_app();
        app.run_line("adj 1");
        let last = app.console.last_log().unwrap();
        assert!(last.text.contains("海峡") && last.text.contains("コスト"), "{last:?}");
        // 選択中プロヴィンスへのフォールバック。
        app.selected = ProvinceId(47);
        app.run_line("adj");
        assert!(app.console.last_log().unwrap().text.contains("→"));
        app.selected = ProvinceId(0);
        app.run_line("adj");
        assert_eq!(app.console.last_log().unwrap().kind, LogKind::Error);
    }

    #[test]
    fn overlays_draw_segments_for_adjacency_and_path() {
        let ctx = egui::Context::default();
        let mut app = japan_app();
        app.run_line("path 1 47");
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 30.0), egui::vec2(1280.0, 770.0));
        let map_size = app.map_size();
        let mut counts = (0, 0);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().with_clip_rect(rect);
            let view = OverlayView {
                camera: &app.camera,
                rect,
                map_size,
            };
            counts.0 = hud::draw_adjacency_overlay(&painter, &view, &app.world, ProvinceId(1));
            counts.1 = hud::draw_path_overlay(&painter, &view, &app.world, path_of(&app).unwrap());
        });
        out.textures_delta.clear();
        assert!(counts.0 >= 1, "北海道の隣接線 (青函海峡) が描かれる");
        assert_eq!(counts.1, path_of(&app).unwrap().provinces.len() - 1);
        // 未選択なら何も描かない。
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let view = OverlayView {
                camera: &app.camera,
                rect,
                map_size,
            };
            assert_eq!(hud::draw_adjacency_overlay(ui.painter(), &view, &app.world, ProvinceId(0)), 0);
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
