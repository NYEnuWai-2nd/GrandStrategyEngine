//! 画面キャプチャ (`--capture-dir <dir>`)。UI Rev3 レビュー用に、主要な画面を台本どおりに作って PNG に保存する。
//!
//! 場面ごとにウィンドウの内寸 (1920×1200 / 1280×720 / 844×390) を指定でき、`ViewportCommand::InnerSize` で合わせ込む。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;
use gsg_core::{ProvinceId, SimCommand};

use crate::GsgApp;

/// 台本の 1 場面。
struct Shot {
    /// 保存するファイル名 (拡張子なし)。
    name: &'static str,
    /// この場面の状態を作る台本番号 (`None` = 直前の状態のまま、ウィンドウの大きさだけ変える)。
    setup: Option<usize>,
    /// ウィンドウの内寸 (論理 pt)。
    size: (f32, f32),
}

const DESKTOP: (f32, f32) = (1920.0, 1200.0);
const LAPTOP: (f32, f32) = (1280.0, 720.0);
const PHONE: (f32, f32) = (844.0, 390.0);

const fn shot(name: &'static str, setup: Option<usize>, size: (f32, f32)) -> Shot {
    Shot { name, setup, size }
}

/// UI Rev3 のレビュー用の場面。主要画面は 1920×1200、メインのプレイ画面は 1280×720 / 844×390 の変種も撮る。
const SHOTS: [Shot; 16] = [
    shot("01_nation_select", Some(0), DESKTOP),
    shot("02_play_player_mode", Some(1), DESKTOP),
    shot("02_play_player_mode_1280x720", None, LAPTOP),
    shot("02_play_player_mode_844x390", None, PHONE),
    shot("03_province_and_army", Some(2), DESKTOP),
    shot("03_province_and_army_1280x720", None, LAPTOP),
    shot("03_province_and_army_844x390", None, PHONE),
    shot("04_diplomacy_and_foreign", Some(3), DESKTOP),
    shot("05_toast_after_failed_order", Some(8), DESKTOP),
    shot("06_unit_and_battle", Some(4), DESKTOP),
    shot("06_unit_and_battle_844x390", None, PHONE),
    shot("07_menu_and_log", Some(5), DESKTOP),
    shot("07_menu_and_log_844x390", None, PHONE),
    shot("08_match_end", Some(6), DESKTOP),
    shot("08_match_end_844x390", None, PHONE),
    shot("09_developer_mode", Some(7), DESKTOP),
];

const SETTLE_FRAMES: u32 = 8;
/// ウィンドウの大きさを合わせる試行回数の上限と、試行の間隔 (フレーム)。
const RESIZE_TRIES: u32 = 24;
const RESIZE_WAIT_FRAMES: u32 = 4;

type Shared = Arc<Mutex<Option<Arc<egui::ColorImage>>>>;

pub struct Capture {
    dir: PathBuf,
    step: usize,
    frames: u32,
    requested: bool,
    shot: Shared,
    /// 場面の開始時に台本を適用済みか。
    started: bool,
    /// 目標の内寸に合わせ込み中の試行回数と待機フレーム。
    resize_tries: u32,
    resize_wait: u32,
    /// 最後に要求したウィンドウの内寸。
    last_request: egui::Vec2,
}

impl Capture {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        Self {
            dir,
            step: 0,
            frames: 0,
            requested: false,
            shot: Shared::default(),
            started: false,
            resize_tries: 0,
            resize_wait: 0,
            last_request: egui::Vec2::ZERO,
        }
    }

    /// 論理内寸が目標に合うまでウィンドウの大きさを要求し続ける。合ったら (あるいは諦めたら) `true`。
    fn fit_window(&mut self, ctx: &egui::Context, target: egui::Vec2) -> bool {
        let cur = ctx.content_rect().size();
        if (cur.x - target.x).abs() <= 1.5 && (cur.y - target.y).abs() <= 1.5 {
            return true;
        }
        if self.resize_wait > 0 {
            self.resize_wait -= 1;
            return false;
        }
        if self.resize_tries >= RESIZE_TRIES {
            eprintln!("capture: ウィンドウを {target:?} にできませんでした (現在 {cur:?})。そのまま撮影します");
            return true;
        }
        // 前回の要求に対する実測の比で補正する (OS の DPI や最小サイズで食い違うため)。
        let base = if self.last_request == egui::Vec2::ZERO { cur } else { self.last_request };
        let req = if self.resize_tries == 0 {
            target
        } else {
            egui::vec2(base.x * target.x / cur.x.max(1.0), base.y * target.y / cur.y.max(1.0))
        };
        self.last_request = req;
        self.resize_tries += 1;
        self.resize_wait = RESIZE_WAIT_FRAMES;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(req));
        false
    }

    pub fn drive(&mut self, app: &mut GsgApp, ctx: &egui::Context) -> bool {
        ctx.request_repaint();
        if self.step >= SHOTS.len() {
            return true;
        }
        let shot = &SHOTS[self.step];
        if !self.requested {
            if !self.started {
                if let Some(id) = shot.setup {
                    setup(id, app, &self.dir);
                }
                self.started = true;
                self.resize_tries = 0;
                self.resize_wait = 0;
                self.last_request = egui::Vec2::ZERO;
            }
            if !self.fit_window(ctx, egui::vec2(shot.size.0, shot.size.1)) {
                self.frames = 0;
                return false;
            }
            self.frames += 1;
            if self.frames > SETTLE_FRAMES {
                let slot = self.shot.clone();
                ctx.request_screenshot(move |img| {
                    if let Ok(mut g) = slot.lock() {
                        *g = Some(img);
                    }
                });
                self.requested = true;
            }
            return false;
        }
        let taken = self.shot.lock().ok().and_then(|mut g| g.take());
        if let Some(img) = taken {
            let path = self.dir.join(format!("{}.png", shot.name));
            match write_png(&path, &img) {
                Ok(()) => println!("captured {} ({}x{})", path.display(), img.resolution()[0], img.resolution()[1]),
                Err(e) => eprintln!("capture failed {}: {e}", path.display()),
            }
            self.step += 1;
            self.frames = 0;
            self.requested = false;
            self.started = false;
        }
        false
    }
}

fn setup(step: usize, app: &mut GsgApp, dir: &Path) {
    match step {
        // 1. 国選択モーダル
        0 => {
            app.saves_dir = dir.join("saves");
        }
        // 2. 通常のプレイ (自領選択なし・クリーンな HUD)
        1 => {
            let ejp = app.find_top_realm("EJP").or_else(|| app.top_realms().first().copied());
            app.begin_match(ejp);
            app.run_line("tick 72");
            app.selected = ProvinceId(0);
            app.selection.clear();
            app.army_panel_open = false;
        }
        // 3. 左中「第1軍」+ 左下「自国プロヴィンス」同時表示
        2 => {
            app.selected = ProvinceId(13);
            if let Some(u) = app.world.units_at(ProvinceId(13)).next().map(|u| u.id) {
                app.selection.set_single(u);
            }
            app.army_panel_open = true;
        }
        // 4. 外国プロヴィンス + 外交ポップアップ
        3 => {
            app.selected = ProvinceId(33);
            app.selection.clear();
            app.army_panel_open = false;
            app.diplomacy_open = true;
        }
        // 5. Rev2 コア戦闘シーン: 宣戦・進軍・戦闘中・左中(戦闘綱引き) + 左下(戦闘県) + 赤アラート + バブル
        4 => {
            app.diplomacy_open = false;
            app.run_line("war EJP CJP");
            let unit = app.world.units_at(ProvinceId(13)).next().map(|u| u.id);
            if let Some(u) = unit {
                app.selection.set_single(u);
            }
            app.order_selected_units_move(ProvinceId(23));
            for _ in 0..400 {
                if !app.world.battles().is_empty() {
                    break;
                }
                app.run_line("tick 1");
            }
            // 数時間戦わせて経過時間 (`h`) と兵力減少を見せる
            app.run_line("tick 6");
            if let Some(b) = app.world.battles().first().cloned() {
                app.selected = b.province;
                if let Some(&uv) = app.world.adjacency().centroids.get(usize::from(b.province.0)) {
                    app.camera.center_on(uv);
                    app.camera.zoom = 2.6;
                }
                if let Some(own_attacker) = b.attackers.iter().chain(&b.defenders).copied().find(|&id| {
                    app.world.unit(id).is_some_and(|u| app.is_player_side(u.owner))
                }) {
                    app.selection.set_single(own_attacker);
                }
            }
            app.army_panel_open = true;
        }
        // 6. 右上メニュー + 右下履歴ポップアップ
        5 => {
            app.camera.reset();
            app.quick_save();
            app.menu_open = true;
            app.log_open = true;
            app.refresh_saves();
        }
        // 7. 終局画面
        6 => {
            app.menu_open = false;
            app.log_open = false;
            if let Some(ejp) = app.player {
                let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
                for state in states {
                    let _ = app.world.apply_command(SimCommand::SetOwner { state, realm: ejp });
                }
            }
            app.run_line("tick 24");
        }
        // 9. 命令失敗のトースト (他国ユニットへの命令。上中央に 6 秒)
        8 => {
            app.diplomacy_open = false;
            app.selected = ProvinceId(0);
            app.selection.clear();
            app.army_panel_open = false;
            let foreign = app.world.units().iter().find(|u| !app.is_player_side(u.owner)).map(|u| u.id);
            if let Some(f) = foreign {
                app.selection.set_single(f);
                app.order_selected_units_move(ProvinceId(13));
                app.selection.clear();
            } else {
                app.notify("他国のユニットには命令できません", true);
            }
        }
        // 8. 開発者モード (画面下中央に開発者帯 + 隣接線 + 内部 ID)
        7 => {
            app.end_screen = crate::session::EndScreen::Dismissed;
            app.ui_mode = crate::ui::UiMode::Developer;
            app.show_adjacency_overlay = true;
            app.selected = ProvinceId(23);
            app.selection.clear();
            app.army_panel_open = false;
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// PNG (依存なしの最小実装: 非圧縮 deflate)
// ---------------------------------------------------------------------------

fn write_png(path: &Path, img: &egui::ColorImage) -> std::io::Result<()> {
    let [w, h] = img.resolution();
    let rgba: &[u8] = img.as_raw();
    std::fs::write(path, encode_png(w as u32, h as u32, rgba))
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, slot) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let stride = w as usize * 4;
    let mut raw = Vec::with_capacity((stride + 1) * h as usize);
    for row in rgba.chunks(stride).take(h as usize) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65535).peekable();
    while let Some(block) = blocks.next() {
        z.push(u8::from(blocks.peek().is_none()));
        z.extend_from_slice(&(block.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_and_adler_match_known_values() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn png_has_signature_and_expected_chunks() {
        let png = encode_png(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]);
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert!(png.windows(4).any(|w| w == b"IHDR") && png.windows(4).any(|w| w == b"IEND"));
    }
}
