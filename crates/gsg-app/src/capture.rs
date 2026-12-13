//! 画面キャプチャ (`--capture-dir <dir>`)。UI レビュー用に、主要な画面を台本どおりに作って PNG に保存し、終了する。
//!
//! 通常の起動では使わない (`GsgApp::capture` が `None`)。World への変更は通常の操作と同じ入口
//! (`run_line` / `begin_match` など) だけを通す。
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;
use gsg_core::{ProvinceId, SimCommand};

use crate::GsgApp;
use crate::ui::hud::InspectorTab;

/// 台本の各場面 (保存するファイル名)。
const SHOTS: [&str; 8] = [
    "01_nation_select",
    "02_play_player_mode",
    "03_inspector_province_battle",
    "04_inspector_unit",
    "05_inspector_units_multi",
    "06_menu_open",
    "07_match_end",
    "08_developer_mode",
];

/// 場面を整えてから撮るまで待つフレーム数 (レイアウトが落ち着くまで)。
const SETTLE_FRAMES: u32 = 6;

type Shared = Arc<Mutex<Option<Arc<egui::ColorImage>>>>;

pub struct Capture {
    dir: PathBuf,
    step: usize,
    frames: u32,
    requested: bool,
    shot: Shared,
}

impl Capture {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        Self { dir, step: 0, frames: 0, requested: false, shot: Shared::default() }
    }

    /// 1 フレーム進める。全場面を撮り終えたら `true` (アプリを閉じてよい)。
    pub fn drive(&mut self, app: &mut GsgApp, ctx: &egui::Context) -> bool {
        ctx.request_repaint();
        if self.step >= SHOTS.len() {
            return true;
        }
        if !self.requested {
            if self.frames == 0 {
                setup(self.step, app, &self.dir);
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
            let path = self.dir.join(format!("{}.png", SHOTS[self.step]));
            match write_png(&path, &img) {
                Ok(()) => println!("captured {}", path.display()),
                Err(e) => eprintln!("capture failed {}: {e}", path.display()),
            }
            self.step += 1;
            self.frames = 0;
            self.requested = false;
        }
        false
    }
}

/// 各場面の準備。
fn setup(step: usize, app: &mut GsgApp, dir: &Path) {
    match step {
        // 国選択はそのまま。
        0 => {
            app.saves_dir = dir.join("saves");
        }
        // 通常のプレイ (プレイヤーモード): 東日本連邦で開始し、数日進めて自領を選ぶ。
        1 => {
            let ejp = app.find_top_realm("EJP").or_else(|| app.top_realms().first().copied());
            app.begin_match(ejp);
            app.run_line("tick 120");
            app.selected = ProvinceId(13);
            app.selection.clear();
            app.inspector_tab = InspectorTab::Province;
        }
        // 戦闘中の県のプロヴィンスタブ (戦闘ボックス): 中日本同盟へ宣戦して攻め込む。
        2 => {
            app.run_line("war EJP CJP");
            let unit = app.world.units_at(ProvinceId(13)).next().map(|u| u.id);
            match unit {
                Some(u) => app.selection.set_single(u),
                None => app.selection.clear(),
            }
            app.order_selected_units_move(ProvinceId(23));
            for _ in 0..400 {
                if !app.world.battles().is_empty() {
                    break;
                }
                app.run_line("tick 1");
            }
            let battle_at = app.world.battles().first().map(|b| b.province);
            app.selected = battle_at.unwrap_or(ProvinceId(23));
            app.selection.clear();
            app.inspector_tab = InspectorTab::Province;
        }
        // ユニットタブ。
        3 => {
            // 戦闘に参加している自陣営のユニットを優先する。
            let own = app
                .world
                .battles()
                .iter()
                .flat_map(|b| b.attackers.iter().chain(b.defenders.iter()))
                .copied()
                .find(|&id| app.world.unit(id).is_some_and(|u| app.is_player_side(u.owner)));
            let any = app.world.units_at(app.selected).next().map(|u| u.id);
            match own.or(any) {
                Some(u) => app.selection.set_single(u),
                None => app.selection.clear(),
            }
            app.inspector_tab = InspectorTab::Unit;
        }
        // 複数選択 (範囲選択の結果): 自陣営のユニットすべて。一覧・合計兵力・「移動先を選ぶ（N 部隊）」。
        4 => {
            let own: Vec<_> = app.world.units().iter().filter(|u| app.is_player_side(u.owner)).map(|u| u.id).collect();
            app.selection.set_many(own);
            app.inspector_tab = InspectorTab::Unit;
        }
        // メニュー (セーブ一覧つき)。
        5 => {
            app.quick_save();
            app.menu_open = true;
            app.refresh_saves();
        }
        // 終局: 全ステートを東日本連邦のものにして 1 日進める。
        6 => {
            app.menu_open = false;
            if let Some(ejp) = app.player {
                let states: Vec<_> = app.world.states.iter().map(|s| s.id).filter(|id| id.0 != 0).collect();
                for state in states {
                    let _ = app.world.apply_command(SimCommand::SetOwner { state, realm: ejp });
                }
            }
            app.run_line("tick 24");
        }
        // 開発者モード (終局画面は閉じる)。
        _ => {
            app.end_screen = crate::session::EndScreen::Dismissed;
            app.ui_mode = crate::ui::UiMode::Developer;
            app.selected = ProvinceId(23);
            app.selection.clear();
            app.inspector_tab = InspectorTab::Province;
        }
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

/// RGBA8 を PNG (8bit RGBA, フィルタなし, 非圧縮 deflate) に符号化する。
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
