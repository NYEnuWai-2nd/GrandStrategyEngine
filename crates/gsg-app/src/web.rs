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
    static SHARE_FEEDBACK: RefCell<Option<(String, bool)>> = const { RefCell::new(None) };
    static DISPLAY_FEEDBACK: RefCell<Option<(String, bool)>> = const { RefCell::new(None) };
}

fn set_storage_warning(user_msg: String, console_detail: String) {
    web_sys::console::warn_1(&JsValue::from_str(&format!("[gsg] {console_detail}")));
    STORAGE_WARNING.with(|slot| *slot.borrow_mut() = Some(user_msg));
}

/// localStorage への永続化失敗があれば 1 回だけ取り出す (HUD トースト・コンソール表示用)。
pub fn take_storage_warning() -> Option<String> {
    STORAGE_WARNING.with(|slot| slot.borrow_mut().take())
}

fn set_share_feedback(msg: String, is_err: bool) {
    SHARE_FEEDBACK.with(|slot| *slot.borrow_mut() = Some((msg, is_err)));
}

/// 結果共有カード処理の非同期通知を取り出す。
pub fn take_share_feedback() -> Option<(String, bool)> {
    SHARE_FEEDBACK.with(|slot| slot.borrow_mut().take())
}

fn set_display_feedback(msg: String, is_err: bool) {
    DISPLAY_FEEDBACK.with(|slot| *slot.borrow_mut() = Some((msg, is_err)));
}

/// 全画面・画面向き切替の非同期通知を取り出す。
pub fn take_display_feedback() -> Option<(String, bool)> {
    DISPLAY_FEEDBACK.with(|slot| slot.borrow_mut().take())
}

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__gsgShare"], js_name = canNativeShare)]
    fn js_can_native_share() -> bool;

    #[wasm_bindgen(js_namespace = ["window", "__gsgShare"], js_name = openUrl)]
    fn js_open_url(url: &str);

    #[wasm_bindgen(js_namespace = ["window", "__gsgShare"], js_name = copyCard)]
    fn js_copy_card(
        card_json: &str,
        map_w: u32,
        map_h: u32,
        map_rgba: &[u8],
        flag_png: &[u8],
    ) -> js_sys::Promise;

    #[wasm_bindgen(js_namespace = ["window", "__gsgShare"], js_name = downloadCard)]
    fn js_download_card(
        card_json: &str,
        map_w: u32,
        map_h: u32,
        map_rgba: &[u8],
        flag_png: &[u8],
        filename: &str,
    ) -> js_sys::Promise;

    #[wasm_bindgen(js_namespace = ["window", "__gsgShare"], js_name = nativeShareCard)]
    fn js_native_share_card(
        card_json: &str,
        map_w: u32,
        map_h: u32,
        map_rgba: &[u8],
        flag_png: &[u8],
        post_text: &str,
        demo_url: &str,
    ) -> js_sys::Promise;
}

pub fn can_native_share() -> bool {
    js_can_native_share()
}

pub fn open_url(url: &str) {
    js_open_url(url);
}

fn handle_share_promise(
    ctx: eframe::egui::Context,
    promise: js_sys::Promise,
    ok_msg: &'static str,
    unsupported_msg: &'static str,
    fail_prefix: &'static str,
) {
    wasm_bindgen_futures::spawn_local(async move {
        match JsFuture::from(promise).await {
            Ok(v) => match v.as_string().as_deref() {
                Some("OK") => set_share_feedback(ok_msg.to_string(), false),
                Some("ABORTED") => set_share_feedback("共有をキャンセルしました".to_string(), false),
                Some("UNSUPPORTED") => set_share_feedback(unsupported_msg.to_string(), true),
                Some(err) => set_share_feedback(format!("{fail_prefix}: {err}"), true),
                None => set_share_feedback(ok_msg.to_string(), false),
            },
            Err(e) => set_share_feedback(format!("{fail_prefix}: {e:?}"), true),
        }
        ctx.request_repaint();
    });
}

pub fn copy_result_card(
    ctx: &eframe::egui::Context,
    summary: &crate::share::ShareSummary,
    map: &crate::share::MapSnapshot,
    flag_png: &[u8],
) {
    let promise = js_copy_card(&summary.to_card_json(), map.width, map.height, &map.rgba, flag_png);
    handle_share_promise(
        ctx.clone(),
        promise,
        "画像をコピーしました（X 投稿欄に Ctrl+V で貼り付けできます）",
        "このブラウザは画像のクリップボードコピーに未対応です（「画像を保存」をご利用ください）",
        "画像をコピーできませんでした",
    );
}

pub fn download_result_card(
    ctx: &eframe::egui::Context,
    summary: &crate::share::ShareSummary,
    map: &crate::share::MapSnapshot,
    flag_png: &[u8],
    filename: &str,
) {
    let promise = js_download_card(
        &summary.to_card_json(),
        map.width,
        map.height,
        &map.rgba,
        flag_png,
        filename,
    );
    handle_share_promise(
        ctx.clone(),
        promise,
        "結果カード画像 (PNG) をダウンロードしました",
        "画像のダウンロードに未対応です",
        "画像を保存できませんでした",
    );
}

pub fn native_share_result_card(
    ctx: &eframe::egui::Context,
    summary: &crate::share::ShareSummary,
    map: &crate::share::MapSnapshot,
    flag_png: &[u8],
) {
    let promise = js_native_share_card(
        &summary.to_card_json(),
        map.width,
        map.height,
        &map.rgba,
        flag_png,
        &summary.post_text(),
        &summary.demo_url,
    );
    handle_share_promise(
        ctx.clone(),
        promise,
        "共有しました",
        "このブラウザは画像付きネイティブ共有に未対応です",
        "共有できませんでした",
    );
}

#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__gsgDisplay"], js_name = isFullscreen)]
    fn js_is_fullscreen() -> bool;

    #[wasm_bindgen(js_namespace = ["window", "__gsgDisplay"], js_name = isTouchDevice)]
    fn js_is_touch_device() -> bool;

    #[wasm_bindgen(js_namespace = ["window", "__gsgDisplay"], js_name = safeInsets)]
    fn js_safe_insets() -> js_sys::Array;

    #[wasm_bindgen(js_namespace = ["window", "__gsgDisplay"], js_name = toggleFullscreen)]
    fn js_toggle_fullscreen() -> js_sys::Promise;

    #[wasm_bindgen(js_namespace = ["window", "__gsgDisplay"], js_name = enterFullscreenLandscape)]
    fn js_enter_fullscreen_landscape() -> js_sys::Promise;
}

pub fn is_fullscreen() -> bool {
    js_is_fullscreen()
}

/// ブラウザの安全領域余白 (`env(safe-area-inset-*)`) を UI 倍率で割って返す。
/// タッチ端末では丸角の潰れ防止の最低余白も自動で乗る。
pub fn safe_insets(ui_scale: f32) -> crate::ui::theme::SafeInsets {
    let arr = js_safe_insets();
    let inv = 1.0 / ui_scale.max(0.5);
    let get = |i: u32| arr.get(i).as_f64().unwrap_or(0.0) as f32 * inv;
    crate::ui::theme::SafeInsets::for_mobile(get(0), get(1), get(2), get(3), js_is_touch_device())
}

pub fn toggle_fullscreen(ctx: &eframe::egui::Context) {
    let ctx = ctx.clone();
    let promise = js_toggle_fullscreen();
    wasm_bindgen_futures::spawn_local(async move {
        match JsFuture::from(promise).await {
            Ok(v) => match v.as_string().as_deref() {
                Some("OK") => set_display_feedback("全画面表示にしました".to_string(), false),
                Some("EXITED") => set_display_feedback("全画面表示を終了しました".to_string(), false),
                Some("UNSUPPORTED") => set_display_feedback(
                    "このブラウザは全画面 API に未対応です（iPhone Safari は共有 →「ホーム画面に追加」で全画面になります）"
                        .to_string(),
                    true,
                ),
                Some(err) => set_display_feedback(format!("全画面表示に切り替えられませんでした: {err}"), true),
                None => {}
            },
            Err(e) => set_display_feedback(format!("全画面表示に切り替えられませんでした: {e:?}"), true),
        }
        ctx.request_repaint();
    });
}

/// タッチ端末の開始操作時に全画面＆横画面ロックを試みる（非対応環境では静かにスキップ）。
pub fn try_auto_fullscreen_landscape() {
    if js_is_touch_device() && !js_is_fullscreen() {
        let promise = js_enter_fullscreen_landscape();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = JsFuture::from(promise).await;
        });
    }
}

fn status(text: &str) {
    if let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("gsg_status"))
    {
        el.set_text_content(Some(text));
    }
}

/// ローディング画面の進捗バー (`#gsg_progress`。2 px 黒枠 + ブランド朱色の塗り) を 0..=1 で進める。
fn progress(fraction: f32) {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let pct = (fraction.clamp(0.0, 1.0) * 100.0).round();
    if let Some(fill) = doc.get_element_by_id("gsg_progress_fill") {
        let _ = fill.set_attribute("style", &format!("width:{pct}%"));
    }
    if let Some(bar) = doc.get_element_by_id("gsg_progress") {
        let _ = bar.set_attribute("aria-valuenow", &format!("{pct}"));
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
        // ファイルの取得が全体の 9 割。残りは描画の準備と最初のフレーム。
        progress(0.9 * i as f32 / total.max(1) as f32);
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

/// 入力がタッチ中心の端末か (`pointer: coarse`)。初回操作ガイドの文言の初期値に使う。
pub fn is_touch_device() -> bool {
    js_is_touch_device()
}

/// GUI 設定 (`gsg:prefs:<key>`) を読む。
pub fn pref_get(key: &str) -> Option<String> {
    local_storage()?.get_item(&format!("{STORAGE_PREFIX}prefs:{key}")).ok().flatten()
}

/// GUI 設定 (`gsg:prefs:<key>`) を書く (失敗は無視する)。
pub fn pref_set(key: &str, value: &str) {
    if let Some(storage) = local_storage() {
        let _ = storage.set_item(&format!("{STORAGE_PREFIX}prefs:{key}"), value);
    }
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
    progress(0.95);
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
