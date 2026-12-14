//! Web (wasm32) 版の起動処理。
//!
//! 1. ページと同じ場所の `manifest.txt` に並んだファイル (アセット一式と日本語フォント) を fetch し、
//!    `gsg_core::vfs` のメモリ上の表へ入れる。アセットを wasm に埋め込まないので、
//!    データだけ差し替えた別のシナリオも再ビルドなしで載せられる。
//! 2. ブラウザの localStorage にある過去のセーブ (`gsg:saves/...`) を表へ戻し、
//!    以後のセーブ・リプレイの書き込みを localStorage へ写す。
//! 3. URL の `#` 以降でシナリオと起動モードを選び、`eframe::WebRunner` でキャンバスに描く。
//!    - `#fictional` を含む: 架空の大陸 (`assets/examples/fictional_continent`)。無ければ試作シナリオ。
//!    - `#dev` を含む: 開発者モード。`#webgl` を含む: WebGPU を使わず WebGL2 で描く。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

use super::{find_assets_dir, GsgApp, Startup, UiMode};

const CANVAS_ID: &str = "gsg_canvas";
const STORAGE_PREFIX: &str = "gsg:";
const SAVES_DIR: &str = "saves";

thread_local! {
    static STORAGE_WARNING: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn set_storage_warning(user_msg: String, console_detail: String) {
    web_sys::console::warn_1(&JsValue::from_str(&format!("[gsg] {console_detail}")));
    STORAGE_WARNING.with(|slot| *slot.borrow_mut() = Some(user_msg));
}

/// localStorage への永続化失敗があれば 1 回だけ取り出す (HUD トースト・コンソール表示用)。
pub fn take_storage_warning() -> Option<String> {
    STORAGE_WARNING.with(|slot| slot.borrow_mut().take())
}

fn status(text: &str) {
    if let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("gsg_status"))
    {
        el.set_text_content(Some(text));
    }
}

async fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    let window = web_sys::window().ok_or("window がありません")?;
    let resp = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|e| format!("{url}: {e:?}"))?;
    let resp: web_sys::Response = resp.dyn_into().map_err(|_| format!("{url}: Response ではありません"))?;
    if !resp.ok() {
        return Err(format!("{url}: HTTP {}", resp.status()));
    }
    let buf = JsFuture::from(resp.array_buffer().map_err(|e| format!("{url}: {e:?}"))?)
        .await
        .map_err(|e| format!("{url}: {e:?}"))?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

/// `manifest.txt` の全ファイルを取得して vfs に入れる (要求は先にすべて出してから順に待つ)。
async fn load_manifest() -> Result<usize, String> {
    let manifest = fetch_bytes("manifest.txt").await?;
    let manifest = String::from_utf8(manifest).map_err(|e| format!("manifest.txt: {e}"))?;
    let paths: Vec<&str> = manifest
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let window = web_sys::window().ok_or("window がありません")?;
    let pending: Vec<(&str, js_sys::Promise)> = paths.iter().map(|p| (*p, window.fetch_with_str(p))).collect();
    let total = pending.len();
    for (i, (path, promise)) in pending.into_iter().enumerate() {
        status(&format!("読み込み中 {}/{total}: {path}", i + 1));
        let resp = JsFuture::from(promise).await.map_err(|e| format!("{path}: {e:?}"))?;
        let resp: web_sys::Response = resp.dyn_into().map_err(|_| format!("{path}: Response ではありません"))?;
        if !resp.ok() {
            return Err(format!("{path}: HTTP {}", resp.status()));
        }
        let buf = JsFuture::from(resp.array_buffer().map_err(|e| format!("{path}: {e:?}"))?)
            .await
            .map_err(|e| format!("{path}: {e:?}"))?;
        gsg_core::vfs::insert(Path::new(path), js_sys::Uint8Array::new(&buf).to_vec());
    }
    Ok(total)
}

fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

/// localStorage のセーブを vfs へ戻し、以後の書き込みを localStorage へ写す。
fn connect_storage() {
    let Some(storage) = local_storage() else {
        web_sys::console::warn_1(&JsValue::from_str(
            "[gsg] localStorage is unavailable; saves exist in memory only",
        ));
        gsg_core::vfs::set_write_hook(Box::new(|path, bytes| {
            if !path.starts_with(SAVES_DIR) || path.ends_with(".tmp") || bytes.is_none() {
                return;
            }
            set_storage_warning(
                "ブラウザの localStorage が使えないため、このタブを閉じるとセーブは消えます".to_string(),
                format!("localStorage unavailable while writing '{path}'"),
            );
        }));
        return;
    };
    let len = storage.length().unwrap_or(0);
    for i in 0..len {
        let Ok(Some(k)) = storage.key(i) else { continue };
        let Some(path) = k.strip_prefix(STORAGE_PREFIX) else { continue };
        if let Ok(Some(v)) = storage.get_item(&k) {
            gsg_core::vfs::insert(Path::new(path), v.into_bytes());
        }
    }
    gsg_core::vfs::set_write_hook(Box::new(|path, bytes| {
        if !path.starts_with(SAVES_DIR) || path.ends_with(".tmp") {
            return;
        }
        let Some(storage) = local_storage() else { return };
        let key = format!("{STORAGE_PREFIX}{path}");
        match bytes {
            Some(b) => {
                if let Ok(text) = std::str::from_utf8(b) {
                    if let Err(e) = storage.set_item(&key, text) {
                        set_storage_warning(
                            "ブラウザの保存容量 (localStorage) 上限のため永続化できませんでした（このタブを閉じると失われます）".to_string(),
                            format!("localStorage.setItem('{key}', {} KiB) failed: {e:?}", text.len() / 1024),
                        );
                    }
                }
            }
            None => {
                if let Err(e) = storage.remove_item(&key) {
                    web_sys::console::warn_1(&JsValue::from_str(&format!(
                        "[gsg] localStorage.removeItem('{key}') failed: {e:?}"
                    )));
                }
            }
        }
    }));
}

fn hash() -> String {
    web_sys::window()
        .and_then(|w| w.location().hash().ok())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// URL ハッシュを切り替えてシナリオを再読み込みする (`index.html` の `hashchange` で再起動)。
pub fn switch_scenario(fictional: bool) {
    let next = crate::ui::screens::build_web_scenario_hash(&hash(), fictional);
    if let Some(w) = web_sys::window() {
        let _ = w.location().set_hash(&next);
    }
}

/// wasm-bindgen が読み込み直後に呼ぶ入口。
pub fn start() {
    wasm_bindgen_futures::spawn_local(async {
        if let Err(e) = run().await {
            status(&format!("起動できませんでした: {e}"));
        }
    });
}

async fn run() -> Result<(), String> {
    let files = load_manifest().await?;
    connect_storage();
    status(&format!("{files} ファイルを読み込みました。描画を準備しています"));

    let h = hash();
    let root = if h.contains("fictional") {
        PathBuf::from("assets/examples/fictional_continent")
    } else {
        PathBuf::from("assets/prototype")
    };
    let assets = find_assets_dir(Some(&root), Path::new("."), None);
    let ui_mode = if h.contains("dev") { UiMode::Developer } else { UiMode::Player };
    let startup = Startup {
        player_tag: None,
        saves_dir: PathBuf::from(SAVES_DIR),
        capture_dir: None,
        capture_error: Arc::new(Mutex::new(None)),
    };

    let mut options = eframe::WebOptions::default();
    if h.contains("webgl") {
        if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
            setup.instance_descriptor.backends = eframe::wgpu::Backends::GL;
        }
    }

    let canvas = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id(CANVAS_ID))
        .ok_or("キャンバスがありません")?
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .map_err(|_| "キャンバスの型が違います")?;

    eframe::WebRunner::new()
        .start(
            canvas,
            options,
            Box::new(move |cc| Ok(Box::new(GsgApp::new(cc, assets, None, ui_mode, startup)))),
        )
        .await
        .map_err(|e: JsValue| format!("{e:?}"))?;
    if let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("gsg_loading"))
    {
        el.remove();
    }
    Ok(())
}
